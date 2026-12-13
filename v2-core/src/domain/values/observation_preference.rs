//! 観察の好み評価（`ObservationPreference`, 1〜5 段階）。
//!
//! 不変条件（Invariant）:
//! - 整数 `1..=5` のみ許容する。未指定は呼び出し側で `Option<ObservationPreference>::None`。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 観察における好み評価値オブジェクト（`1..=5`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct ObservationPreference(u8);

impl ObservationPreference {
    /// 外部入力 `u8` から `ObservationPreference` を生成する（`1..=5` 以外は `DomainValidationError`）。
    pub fn new(raw: u8) -> Result<Self, DomainValidationError> {
        if !(1..=5).contains(&raw) {
            return Err(DomainValidationError::new(
                "preference",
                "OUT_OF_RANGE",
                format!("preference must be in 1..=5, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値（`i64`）から `ObservationPreference` を復元する（範囲外は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if !(1..=5).contains(&raw) {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted preference must be in 1..=5, got {raw}"),
            ));
        }
        Ok(Self(raw as u8))
    }

    /// 内部の `u8` 値を返す。
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// SQLite 格納用の `i64` 値を返す。
    pub const fn as_db_i64(self) -> i64 {
        self.0 as i64
    }
}

impl fmt::Display for ObservationPreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for ObservationPreference {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: u8 = u8::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::ObservationPreference;

    /// 好み評価（ObservationPreference）が 1〜5 のみ受理し範囲外を拒否すること
    #[test]
    fn validates_1_to_5_preference_range() {
        assert!(ObservationPreference::new(0).is_err());
        assert_eq!(ObservationPreference::new(1).expect("1").as_u8(), 1);
        assert_eq!(ObservationPreference::new(5).expect("5").as_u8(), 5);
        assert!(ObservationPreference::new(6).is_err());
        assert!(ObservationPreference::from_db_i64(6, "honey_observations", "preference").is_err());
    }
}
