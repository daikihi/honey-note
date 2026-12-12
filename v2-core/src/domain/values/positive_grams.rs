//! 内容量・正のグラム数（`PositiveGrams`）。
//!
//! 不変条件（Invariants、設計仕様 §3.1）:
//! - 単位はグラム（g）。`NonZeroU32`（1〜4,294,967,295 g）のみ許容し、`0` は拒否する。
//! - 未指定は呼び出し側で `Option<PositiveGrams>::None`（DB では `NULL`）とする。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::num::NonZeroU32;

/// グラム単位の正の内容量を表す値オブジェクト（`1..=u32::MAX` g）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct PositiveGrams(NonZeroU32);

impl PositiveGrams {
    /// 外部入力 `u32` から `PositiveGrams` を生成する（`0` は `DomainValidationError`）。
    pub fn new(raw: u32) -> Result<Self, DomainValidationError> {
        let non_zero: NonZeroU32 = NonZeroU32::new(raw).ok_or_else(|| {
            DomainValidationError::new(
                "volume_grams",
                "MUST_BE_POSITIVE",
                "volume_grams must be >= 1 g",
            )
        })?;
        Ok(Self(non_zero))
    }

    /// DB カラム値（`i64`）から `PositiveGrams` を復元する（`<= 0` または `> u32::MAX` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let source_location: String = source_location.into();
        let field: String = field.into();
        let u32_val: u32 = u32::try_from(raw).map_err(|_| {
            DataIntegrityError::new(
                source_location.clone(),
                field.clone(),
                format!("persisted volume_grams out of 1..=u32::MAX range: {raw}"),
            )
        })?;
        let non_zero: NonZeroU32 = NonZeroU32::new(u32_val).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                "persisted volume_grams must be >= 1, got 0",
            )
        })?;
        Ok(Self(non_zero))
    }

    /// 内部の `NonZeroU32` 値を返す。
    pub const fn as_non_zero_u32(self) -> NonZeroU32 {
        self.0
    }

    /// グラム数（`u32`）を返す。
    pub const fn as_u32(self) -> u32 {
        self.0.get()
    }

    /// SQLite 格納用の `i64` 値を返す。
    pub const fn as_db_i64(self) -> i64 {
        self.0.get() as i64
    }
}

impl fmt::Display for PositiveGrams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}g", self.0.get())
    }
}

impl<'de> Deserialize<'de> for PositiveGrams {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: u32 = u32::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::PositiveGrams;

    /// PositiveGrams が 0 を拒否し、1g〜u32::MAX g を受理すること
    #[test]
    fn enforces_non_zero_u32_boundaries() {
        assert!(PositiveGrams::new(0).is_err());
        let min: PositiveGrams = PositiveGrams::new(1).expect("min 1g");
        assert_eq!(min.as_u32(), 1);
        assert_eq!(min.to_string(), "1g");

        let max: PositiveGrams = PositiveGrams::new(u32::MAX).expect("max u32");
        assert_eq!(max.as_u32(), u32::MAX);
        assert_eq!(max.as_db_i64(), i64::from(u32::MAX));
    }

    /// DB 読込時の 0・負数・u32::MAX 超過を DataIntegrityError で拒否し、呼び出し元の位置情報を保持すること
    #[test]
    fn db_loader_rejects_zero_negative_and_overflow() {
        let zero_err = PositiveGrams::from_db_i64(0, "honey_product_variants", "volume_grams")
            .expect_err("0 must fail");
        assert_eq!(zero_err.source_location, "honey_product_variants");
        assert_eq!(zero_err.field, "volume_grams");

        let neg_err = PositiveGrams::from_db_i64(-10, "honey_product_variants", "volume_grams")
            .expect_err("negative must fail");
        assert_eq!(neg_err.source_location, "honey_product_variants");
        assert_eq!(neg_err.field, "volume_grams");

        let over: i64 = i64::from(u32::MAX) + 1;
        assert!(
            PositiveGrams::from_db_i64(over, "honey_product_variants", "volume_grams").is_err()
        );
        let ok: PositiveGrams =
            PositiveGrams::from_db_i64(i64::from(u32::MAX), "honey_product_variants", "volume_grams")
                .expect("u32::MAX valid");
        assert_eq!(ok.as_u32(), u32::MAX);
    }
}
