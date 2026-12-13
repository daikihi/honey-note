//! ユーザー内自動連番（`SerialNumber`）およびシステム表示管理番号フォーマット。
//!
//! 不変条件（Invariants、設計仕様 §4）:
//! - ユーザー内で採番される不変・重複なし・再利用なしの正整数（`u64 >= 1`）。
//! - システム表示管理番号は `U{UserId}-{ユーザー内連番:最低6桁ゼロ埋め}`（例: `U42-000125`）。
//!   6 桁を超えても切り詰めない（例: `1_000_000` -> `U42-1000000`）。
//! - SQLite の `INTEGER`（`i64`）変換時に `i64::MAX` 超過を `DaoConversionError` として明示エラーにする。

use crate::domain::id::UserId;
use crate::error::{DaoConversionError, DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// ユーザー内の物理ボトル連番を表す値オブジェクト（`u64 >= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct SerialNumber(u64);

impl SerialNumber {
    /// `u64` から `SerialNumber` を生成する（`0` は `DomainValidationError`）。
    pub fn new(raw: u64) -> Result<Self, DomainValidationError> {
        if raw == 0 {
            return Err(DomainValidationError::new(
                "serial_number",
                "INVALID_SERIAL_NUMBER",
                "serial_number must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// SQLite の `INTEGER`（`i64`）へ変換する（`i64::MAX` 超過は `DaoConversionError`）。
    pub fn to_db_i64(self) -> Result<i64, DaoConversionError> {
        i64::try_from(self.0).map_err(|_| {
            DaoConversionError::new(
                "serial_number",
                "i64",
                format!("serial_number {} exceeds i64::MAX", self.0),
            )
        })
    }

    /// DB カラム値（`i64`）から `SerialNumber` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted serial_number must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw as u64))
    }

    /// 内部の `u64` 値を返す。
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    /// システム表示管理番号（`U{UserId}-{最低6桁ゼロ埋め}`、6 桁超過非切詰）を返す。
    pub fn format_display(self, owner_user_id: UserId) -> String {
        format!("U{}-{:06}", owner_user_id.as_i64(), self.0)
    }
}

impl fmt::Display for SerialNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for SerialNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: u64 = u64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::SerialNumber;
    use crate::domain::id::UserId;
    use crate::error::DaoConversionError;

    /// システム表示管理番号が U{UserId}-{最低6桁} で整形され、6 桁超過時に切り詰めないこと
    #[test]
    fn formats_display_management_number_with_min_6_digits_without_truncation() {
        let user_id: UserId = UserId::new(42).expect("valid user id");
        let n1: SerialNumber = SerialNumber::new(125).expect("valid serial");
        assert_eq!(n1.format_display(user_id), "U42-000125");

        let n_over_6: SerialNumber = SerialNumber::new(1_234_567).expect("valid 7-digit serial");
        assert_eq!(n_over_6.format_display(user_id), "U42-1234567");
    }

    /// SerialNumber の 0 拒否および u64 -> i64 超過時の DaoConversionError を検証すること
    #[test]
    fn rejects_zero_and_detects_i64_overflow() {
        assert!(SerialNumber::new(0).is_err());
        assert!(SerialNumber::from_db_i64(0, "honey_bottles", "serial_number").is_err());

        let too_large: SerialNumber =
            SerialNumber::new((i64::MAX as u64) + 1).expect("valid u64 serial");
        let err: DaoConversionError = too_large.to_db_i64().expect_err("must overflow i64");
        assert_eq!(err.field, "serial_number");
        assert_eq!(err.target_type, "i64");
    }
}
