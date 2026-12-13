//! 書き込みトランザクション識別子（`TransactionId`, UUID v4）。
//!
//! 不変条件（Invariants）:
//! - UUID v4（Random）のみ許容する。
//! - 永続化文字列は小文字ハイフン区切り（36 文字）の正規 UUID v4 形式とする。
//! - DB 読込時は大文字混入・前後空白・v4 以外の UUID を自動変換せず `DataIntegrityError` として拒否する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use uuid::{Uuid, Variant, Version};

/// DB トランザクション試行の一意識別子（UUID v4）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransactionId(Uuid);

impl TransactionId {
    /// 新しい UUID v4 の `TransactionId` を採番する。
    pub fn new_v4() -> Self {
        Self(Uuid::new_v4())
    }

    /// 既存の `Uuid` から `TransactionId` を構築する（RFC4122 UUID v4 以外は `DomainValidationError`）。
    pub fn from_uuid(raw: Uuid) -> Result<Self, DomainValidationError> {
        if raw.get_version() != Some(Version::Random) || raw.get_variant() != Variant::RFC4122 {
            return Err(DomainValidationError::new(
                "transaction_id",
                "INVALID_UUID_V4",
                "transaction_id must be an RFC4122 UUID v4",
            ));
        }
        Ok(Self(raw))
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
                "persisted transaction_id must be RFC4122 UUID v4",
            ));
        }
        let canonical: String = parsed.hyphenated().to_string();
        if canonical != raw {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "persisted transaction_id must be lowercase hyphenated canonical UUID v4",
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

impl fmt::Display for TransactionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let formatted: String = self.to_hyphenated_lower();
        f.write_str(&formatted)
    }
}

impl Serialize for TransactionId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let formatted: String = self.to_hyphenated_lower();
        serializer.serialize_str(&formatted)
    }
}

impl<'de> Deserialize<'de> for TransactionId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: Uuid = Uuid::deserialize(deserializer)?;
        Self::from_uuid(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::TransactionId;
    use uuid::Uuid;

    /// TransactionId が小文字ハイフン区切りの正規 UUID v4 として生成・復元できること
    #[test]
    fn generates_and_round_trips_canonical_uuid_v4() {
        let tx_id: TransactionId = TransactionId::new_v4();
        let text: String = tx_id.to_hyphenated_lower();
        assert_eq!(text.len(), 36);
        let parsed: TransactionId =
            TransactionId::from_db_str(&text, "db_transactions", "transaction_id")
                .expect("valid db uuid v4");
        assert_eq!(parsed, tx_id);
    }

    /// UUID v4 以外・NCS variant・大文字混入・前後空白混入の DB 値を自動修復せず拒否し、RFC4122 v4 を受理すること
    #[test]
    fn rejects_non_v4_and_uppercase_or_untrimmed_db_uuid() {
        let nil_uuid: Uuid = Uuid::nil();
        assert!(TransactionId::from_uuid(nil_uuid).is_err());

        let ncs_str: &str = "00000000-0000-4000-0000-000000000000";
        let ncs_uuid: Uuid = Uuid::parse_str(ncs_str).expect("parse ncs");
        assert!(TransactionId::from_uuid(ncs_uuid).is_err());
        assert!(TransactionId::from_db_str(ncs_str, "db_transactions", "transaction_id").is_err());

        let rfc_str: &str = "00000000-0000-4000-8000-000000000000";
        let rfc_uuid: Uuid = Uuid::parse_str(rfc_str).expect("parse rfc");
        assert!(TransactionId::from_uuid(rfc_uuid).is_ok());
        assert!(TransactionId::from_db_str(rfc_str, "db_transactions", "transaction_id").is_ok());

        let tx_id: TransactionId = TransactionId::new_v4();
        let upper: String = tx_id.to_hyphenated_lower().to_ascii_uppercase();
        assert!(TransactionId::from_db_str(&upper, "db_transactions", "transaction_id").is_err());

        let padded: String = format!(" {} ", tx_id.to_hyphenated_lower());
        assert!(TransactionId::from_db_str(&padded, "db_transactions", "transaction_id").is_err());
    }
}
