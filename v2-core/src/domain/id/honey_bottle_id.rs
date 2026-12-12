//! 物理ボトル識別子（`HoneyBottleId`）。
//!
//! 不変条件（Invariant）:
//! - `honey_bottles.id` に対応する不変の DB 内部 PK（`>= 1`）。
//! - ユーザー内連番（`SerialNumber`）とは独立した概念である。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `honey_bottles.id` および 1:1 Snapshot の主キーとなる不変ボトル識別子（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct HoneyBottleId(i64);

impl HoneyBottleId {
    /// 外部入力から `HoneyBottleId` を生成する（`<= 0` は `DomainValidationError`）。
    pub fn new(raw: i64) -> Result<Self, DomainValidationError> {
        if raw < 1 {
            return Err(DomainValidationError::new(
                "honey_bottle_id",
                "INVALID_ID",
                "honey_bottle_id must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値から `HoneyBottleId` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted honey_bottle_id must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// 内部の `i64` 値を返す。
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

impl fmt::Display for HoneyBottleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for HoneyBottleId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: i64 = i64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::HoneyBottleId;

    /// 正の HoneyBottleId を受理し、入力および DB 読込時の 0 以下を拒否すること
    #[test]
    fn validates_positive_honey_bottle_id() {
        let id: HoneyBottleId = HoneyBottleId::new(100).expect("valid bottle id");
        assert_eq!(id.as_i64(), 100);
        assert!(HoneyBottleId::new(0).is_err());
        assert!(HoneyBottleId::from_db_i64(-1, "honey_bottles", "id").is_err());
    }
}
