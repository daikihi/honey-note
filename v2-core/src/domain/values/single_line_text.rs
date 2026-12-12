//! 単一行任意テキスト値オブジェクト（`SingleLineText`）。
//!
//! 責務・不変条件（Invariants）:
//! - 商品・スナップショット・観察の任意単一行属性（`honey_type`, `origin_country`, `origin_region`,
//!   `origin_city`, `color_category`, `color_hex`, `aroma_type`, `usage`, `tags`）を統一的に検証・正規化する。
//! - 入力時（`from_input`）: Trim + Unicode NFC 正規化・改行/制御文字/NUL 拒否・1〜1024 スカラー値。
//! - DB 読込時（`from_db_str`）: 自動修復（Trim/NFC）せず未正規化・制御文字・範囲外を `DataIntegrityError` で拒否。

use crate::domain::values::text::{
    normalize_single_line_text, validate_persisted_single_line_text,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 単一行任意属性の最大 Unicode スカラー値数。
pub const SINGLE_LINE_TEXT_MAX_SCALARS: usize = 1024;

/// Trim + NFC 正規化済みの単一行任意テキスト値オブジェクト（1..=1024 スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct SingleLineText(String);

impl SingleLineText {
    /// 外部入力文字列から `SingleLineText` を生成する（Trim + NFC・制御文字拒否）。
    pub fn from_input(field: &str, raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String =
            normalize_single_line_text(raw, field, SINGLE_LINE_TEXT_MAX_SCALARS)?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `SingleLineText` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_single_line_text(
            raw,
            source_location,
            field,
            SINGLE_LINE_TEXT_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SingleLineText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SingleLineText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input("text", &raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::SingleLineText;

    /// 単一行任意テキストの Trim+NFC 正規化と、空白のみ・改行・DB 未正規化値の拒否を検証すること
    #[test]
    fn normalizes_input_and_rejects_unnormalized_db_values() {
        let ok: SingleLineText =
            SingleLineText::from_input("origin_city", " 松本市か\u{3099} ").expect("valid");
        assert_eq!(ok.as_str(), "松本市が");

        assert!(SingleLineText::from_input("tags", "   ").is_err());
        assert!(SingleLineText::from_input("tags", "a\nb").is_err());
        assert!(SingleLineText::from_db_str(" 松本市", "honey_products", "origin_city").is_err());
        assert!(
            SingleLineText::from_db_str("か\u{3099}", "honey_observations", "tags").is_err()
        );
    }
}
