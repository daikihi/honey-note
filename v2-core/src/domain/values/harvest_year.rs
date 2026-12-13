//! 採蜜年（`HarvestYear`）。
//!
//! 不変条件（Invariants、設計仕様 §3.1）:
//! - 1〜9999 の西暦整数（`u16`）。
//! - 未来の採蜜年であってもドメインエラーにはしない（UI 警告は別責務）。
//! - 未指定は呼び出し側で `Option<HarvestYear>::None`（DB では `NULL`）とし、0 へ変換しない。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 採蜜年の最小値。
pub const HARVEST_YEAR_MIN: u16 = 1;
/// 採蜜年の最大値。
pub const HARVEST_YEAR_MAX: u16 = 9999;

/// 採蜜年を表す値オブジェクト（`1..=9999`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct HarvestYear(u16);

impl HarvestYear {
    /// 外部入力整数から `HarvestYear` を生成する（`1..=9999` 以外は `DomainValidationError`）。
    pub fn new(raw: u16) -> Result<Self, DomainValidationError> {
        if !(HARVEST_YEAR_MIN..=HARVEST_YEAR_MAX).contains(&raw) {
            return Err(DomainValidationError::new(
                "harvest_year",
                "OUT_OF_RANGE",
                format!("harvest_year must be in {HARVEST_YEAR_MIN}..={HARVEST_YEAR_MAX}, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値（`i64`）から `HarvestYear` を復元する（範囲外は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < i64::from(HARVEST_YEAR_MIN) || raw > i64::from(HARVEST_YEAR_MAX) {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted harvest_year must be in 1..=9999, got {raw}"),
            ));
        }
        Ok(Self(raw as u16))
    }

    /// 内部の `u16` 値を返す。
    pub const fn as_u16(self) -> u16 {
        self.0
    }

    /// SQLite 格納用の `i64` 値を返す。
    pub const fn as_db_i64(self) -> i64 {
        self.0 as i64
    }
}

impl fmt::Display for HarvestYear {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for HarvestYear {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: u16 = u16::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::HarvestYear;

    /// HarvestYear の 1〜9999 境界を検証し、未来年もドメインエラーにしないこと
    #[test]
    fn enforces_1_to_9999_boundary_and_allows_future_year() {
        assert!(HarvestYear::new(0).is_err());
        assert_eq!(HarvestYear::new(1).expect("min").as_u16(), 1);
        assert_eq!(HarvestYear::new(2099).expect("future allowed").as_u16(), 2099);
        assert_eq!(HarvestYear::new(9999).expect("max").as_u16(), 9999);
        assert!(HarvestYear::new(10_000).is_err());
    }

    /// DB 読込時の範囲外（0・負数・10000）を DataIntegrityError で拒否すること
    #[test]
    fn db_loader_rejects_out_of_range_values() {
        assert!(HarvestYear::from_db_i64(0, "honey_product_variants", "harvest_year").is_err());
        assert!(HarvestYear::from_db_i64(10_000, "honey_product_variants", "harvest_year").is_err());
        assert!(HarvestYear::from_db_i64(-1, "honey_product_variants", "harvest_year").is_err());
        assert_eq!(
            HarvestYear::from_db_i64(2026, "honey_product_variants", "harvest_year")
                .expect("valid")
                .as_u16(),
            2026
        );
    }
}
