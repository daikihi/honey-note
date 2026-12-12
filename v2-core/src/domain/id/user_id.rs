//! ユーザー識別子（`UserId`）。
//!
//! 不変条件（Invariant）:
//! - 正の 64 ビット符号付き整数（`>= 1`）のみ許容する。
//! - DB 読込時の `<= 0` は自動修復せず `DataIntegrityError` を返す。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `users.id` に対応する不変のユーザー内部識別子（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct UserId(i64);

impl UserId {
    /// 外部入力から `UserId` を生成する（`<= 0` は `DomainValidationError`）。
    pub fn new(raw: i64) -> Result<Self, DomainValidationError> {
        if raw < 1 {
            return Err(DomainValidationError::new(
                "user_id",
                "INVALID_ID",
                "user_id must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値から `UserId` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted user_id must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// 内部の `i64` 値を返す。
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for UserId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: i64 = i64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::UserId;
    use crate::error::{DataIntegrityError, DomainValidationError};

    /// 正の UserId を受理し、0 および負数を DomainValidationError で拒否すること
    #[test]
    fn accepts_positive_id_and_rejects_zero_or_negative() {
        let id: UserId = UserId::new(42).expect("valid user id");
        assert_eq!(id.as_i64(), 42);
        assert_eq!(id.to_string(), "42");

        let zero_err: DomainValidationError = UserId::new(0).expect_err("0 must fail");
        assert_eq!(zero_err.code, "INVALID_ID");
        assert!(UserId::new(-1).is_err());
    }

    /// DB 読込時の 0 以下を DataIntegrityError として拒否すること
    #[test]
    fn db_loader_rejects_non_positive_with_data_integrity_error() {
        let ok: UserId = UserId::from_db_i64(1, "users", "id").expect("valid db id");
        assert_eq!(ok.as_i64(), 1);

        let err: DataIntegrityError =
            UserId::from_db_i64(0, "users", "id").expect_err("db 0 must fail");
        assert_eq!(err.source_location, "users");
        assert_eq!(err.field, "id");
    }
}
