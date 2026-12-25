//! 冪等性リクエスト識別子（`RequestId`, UUID v4）。
//!
//! 不変条件（Invariants）:
//! - Frontend が操作ごとに生成する UUID v4（リトライ時は同一値を再送）。
//! - 永続化文字列は小文字ハイフン区切り（36 文字）の正規 UUID v4 形式とする。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use uuid::{Uuid, Variant, Version};

/// `idempotency_keys.request_id` に対応する冪等性キー（UUID v4）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestId(Uuid);

impl RequestId {
    /// 新しい UUID v4 の `RequestId` を生成する（主にテスト・バッチ用）。
    pub fn new_v4() -> Self {
        Self(Uuid::new_v4())
    }

    /// 既存の `Uuid` から `RequestId` を構築する（RFC4122 UUID v4 以外は `DomainValidationError`）。
    pub fn from_uuid(raw: Uuid) -> Result<Self, DomainValidationError> {
        if raw.get_version() != Some(Version::Random) || raw.get_variant() != Variant::RFC4122 {
            return Err(DomainValidationError::new(
                "request_id",
                "INVALID_UUID_V4",
                "request_id must be an RFC4122 UUID v4",
            ));
        }
        Ok(Self(raw))
    }

    /// 外部入力文字列を厳格な RFC4122 UUID v4 としてパースする。
    pub fn parse_str(raw: &str) -> Result<Self, DomainValidationError> {
        let trimmed: &str = raw.trim();
        let parsed: Uuid = Uuid::parse_str(trimmed).map_err(|_| {
            DomainValidationError::new(
                "request_id",
                "INVALID_UUID_V4",
                "request_id must be a valid RFC4122 UUID v4",
            )
        })?;
        Self::from_uuid(parsed)
    }

    /// DB カラム文字列から厳格に復元する（小文字ハイフン区切り UUID v4 以外は `DataIntegrityError`）。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let source_location: String = source_location.into();
        let field: String = field.into();

        let parsed: Uuid = Uuid::parse_str(raw).map_err(|e| {
            DataIntegrityError::new(
                source_location.clone(),
                field.clone(),
                format!("invalid UUID string: {e}"),
            )
        })?;
        if parsed.get_version() != Some(Version::Random)
            || parsed.get_variant() != Variant::RFC4122
        {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "persisted request_id must be RFC4122 UUID v4",
            ));
        }
        let canonical: String = parsed.hyphenated().to_string();
        if canonical != raw {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "persisted request_id must be lowercase hyphenated canonical UUID v4",
            ));
        }
        Ok(Self(parsed))
    }

    /// 内部の `Uuid` を返す。
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }

    /// 小文字ハイフン区切りの正規 UUID 文字列を返す。
    pub fn to_hyphenated_lower(self) -> String {
        self.0.hyphenated().to_string()
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let formatted: String = self.to_hyphenated_lower();
        f.write_str(&formatted)
    }
}

impl Serialize for RequestId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let formatted: String = self.to_hyphenated_lower();
        serializer.serialize_str(&formatted)
    }
}

impl<'de> Deserialize<'de> for RequestId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: Uuid = Uuid::deserialize(deserializer)?;
        Self::from_uuid(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::RequestId;
    use uuid::Uuid;

    /// RequestId が RFC4122 UUID v4 のみを受理し、NCS variant や nil UUID を拒否すること
    #[test]
    fn generates_and_validates_request_id_v4() {
        let req_id: RequestId = RequestId::new_v4();
        let text: String = req_id.to_hyphenated_lower();
        let parsed: RequestId =
            RequestId::from_db_str(&text, "idempotency_keys", "request_id").expect("valid db v4");
        assert_eq!(parsed, req_id);
        assert!(RequestId::from_uuid(Uuid::nil()).is_err());

        let ncs_str: &str = "00000000-0000-4000-0000-000000000000";
        let ncs_uuid: Uuid = Uuid::parse_str(ncs_str).expect("parse ncs");
        assert!(RequestId::from_uuid(ncs_uuid).is_err());
        assert!(RequestId::from_db_str(ncs_str, "idempotency_keys", "request_id").is_err());

        let rfc_str: &str = "00000000-0000-4000-8000-000000000000";
        let rfc_uuid: Uuid = Uuid::parse_str(rfc_str).expect("parse rfc");
        assert!(RequestId::from_uuid(rfc_uuid).is_ok());
        assert!(RequestId::from_db_str(rfc_str, "idempotency_keys", "request_id").is_ok());
    }
}
