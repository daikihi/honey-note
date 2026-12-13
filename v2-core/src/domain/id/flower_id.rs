//! 蜜源花マスター識別子（`FlowerId`）。
//!
//! 不変条件（Invariant）:
//! - 正の整数（`>= 1`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `flowers.id` に対応する蜜源花識別子（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct FlowerId(i64);

impl FlowerId {
    /// 外部入力から `FlowerId` を生成する（`<= 0` は `DomainValidationError`）。
    pub fn new(raw: i64) -> Result<Self, DomainValidationError> {
        if raw < 1 {
            return Err(DomainValidationError::new(
                "flower_id",
                "INVALID_ID",
                "flower_id must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値から `FlowerId` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted flower_id must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// 内部の `i64` 値を返す。
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

impl fmt::Display for FlowerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for FlowerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: i64 = i64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::FlowerId;

    /// 正の FlowerId を受理し、入力および DB 読込時の 0 以下を拒否すること
    #[test]
    fn validates_positive_flower_id() {
        let id: FlowerId = FlowerId::new(25).expect("valid flower id");
        assert_eq!(id.as_i64(), 25);
        assert!(FlowerId::new(0).is_err());
        assert!(FlowerId::from_db_i64(-3, "flowers", "id").is_err());
    }
}
