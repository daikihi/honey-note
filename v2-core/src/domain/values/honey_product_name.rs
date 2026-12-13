//! 蜂蜜商品名（`HoneyProductName`）。
//!
//! 不変条件（Invariants、設計仕様 §3.1）:
//! - Trim + Unicode NFC 正規化済みの単一行文字列。
//! - 1〜1024 Unicode スカラー値（NULL 不可）。
//! - 改行・制御文字・NUL を拒否。DB 読込時は自動修復せず `DataIntegrityError` を返す。

use crate::domain::values::text::{
    normalize_single_line_text, validate_persisted_single_line_text,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 商品名の最大 Unicode スカラー値数。
pub const HONEY_PRODUCT_NAME_MAX_SCALARS: usize = 1024;

/// 蜂蜜商品名を表す値オブジェクト（1..=1024 Unicode スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct HoneyProductName(String);

impl HoneyProductName {
    /// 外部入力文字列から `HoneyProductName` を生成する（Trim + NFC 適用）。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String =
            normalize_single_line_text(raw, "name_jp", HONEY_PRODUCT_NAME_MAX_SCALARS)?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `HoneyProductName` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_single_line_text(
            raw,
            source_location,
            field,
            HONEY_PRODUCT_NAME_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HoneyProductName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for HoneyProductName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{HoneyProductName, HONEY_PRODUCT_NAME_MAX_SCALARS};

    /// 絵文字を含む 1〜1024 Unicode スカラー値の境界を正確に検証すること
    #[test]
    fn enforces_1_to_1024_unicode_scalar_boundary_including_emoji() {
        let min_name: HoneyProductName = HoneyProductName::from_input("🍯").expect("1 scalar");
        assert_eq!(min_name.as_str(), "🍯");

        let exact_max: String = "あ".repeat(HONEY_PRODUCT_NAME_MAX_SCALARS);
        let max_name: HoneyProductName =
            HoneyProductName::from_input(&exact_max).expect("1024 scalars");
        assert_eq!(max_name.as_str().chars().count(), 1024);

        let over_max: String = "あ".repeat(HONEY_PRODUCT_NAME_MAX_SCALARS + 1);
        assert!(HoneyProductName::from_input(&over_max).is_err());
    }

    /// DB 読込時に未 Trim や NFD の不正値を自動修復せず拒否すること
    #[test]
    fn rejects_corrupted_db_value_without_repair() {
        assert!(HoneyProductName::from_db_str(" アカシア", "honey_products", "name_jp").is_err());
        assert!(HoneyProductName::from_db_str("か\u{3099}", "honey_products", "name_jp").is_err());
    }
}
