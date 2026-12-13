//! ボトルメモ識別子（`BottleMemoId`）。
//!
//! 不変条件（Invariant）:
//! - 正の整数（`>= 1`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `honey_bottle_memos.id` に対応するボトルメモ識別子（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct BottleMemoId(i64);

impl BottleMemoId {
    /// 外部入力から `BottleMemoId` を生成する（`<= 0` は `DomainValidationError`）。
    pub fn new(raw: i64) -> Result<Self, DomainValidationError> {
        if raw < 1 {
            return Err(DomainValidationError::new(
                "bottle_memo_id",
                "INVALID_ID",
                "bottle_memo_id must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値から `BottleMemoId` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted bottle_memo_id must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// 内部の `i64` 値を返す。
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

impl fmt::Display for BottleMemoId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for BottleMemoId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: i64 = i64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::BottleMemoId;

    /// 正の BottleMemoId を受理し、入力および DB 読込時の 0 以下を拒否すること
    #[test]
    fn validates_positive_bottle_memo_id() {
        let id: BottleMemoId = BottleMemoId::new(9).expect("valid memo id");
        assert_eq!(id.as_i64(), 9);
        assert!(BottleMemoId::new(0).is_err());
        assert!(BottleMemoId::from_db_i64(-2, "honey_bottle_memos", "id").is_err());
    }
}
