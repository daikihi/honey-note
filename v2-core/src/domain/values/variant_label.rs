//! 商品バリエーションラベル（`VariantLabel`）。
//!
//! 不変条件（Invariants）:
//! - Trim + Unicode NFC 正規化済みの単一行文字列（1〜256 Unicode スカラー値）。

use crate::domain::values::text::{
    normalize_single_line_text, validate_persisted_single_line_text,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// バリエーションラベルの最大 Unicode スカラー値数。
pub const VARIANT_LABEL_MAX_SCALARS: usize = 256;

/// 商品バリエーションの表示ラベル（例: 「300g 瓶」「限定ラベル」、1..=256 スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct VariantLabel(String);

impl VariantLabel {
    /// 外部入力文字列から `VariantLabel` を生成する（Trim + NFC 適用）。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String =
            normalize_single_line_text(raw, "variant_label", VARIANT_LABEL_MAX_SCALARS)?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `VariantLabel` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_single_line_text(
            raw,
            source_location,
            field,
            VARIANT_LABEL_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VariantLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for VariantLabel {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::VariantLabel;

    /// VariantLabel の Trim+NFC・空文字拒否・DB 未 Trim 拒否を検証すること
    #[test]
    fn validates_variant_label_bounds() {
        let label: VariantLabel = VariantLabel::from_input(" 300g 瓶 ").expect("valid");
        assert_eq!(label.as_str(), "300g 瓶");
        assert!(VariantLabel::from_input("").is_err());
        assert!(VariantLabel::from_db_str(" 300g 瓶 ", "honey_product_variants", "variant_label").is_err());
    }
}
