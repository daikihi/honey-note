//! ユーザー表示名（`DisplayName`）。
//!
//! 不変条件（Invariants、Phase 2 §7.1 / v1 PR #118 継承）:
//! - Trim + Unicode NFC 正規化済みの単一行文字列（1〜50 Unicode スカラー値）。
//! - 改行・タブ・NUL・その他制御文字を拒否する。
//! - DB 読込時は自動 Trim / NFC を行わず、違反は `DataIntegrityError` として拒否する。

use crate::domain::values::text::{
    normalize_single_line_text, validate_persisted_single_line_text,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// ユーザー表示名の最大 Unicode スカラー値数。
pub const DISPLAY_NAME_MAX_SCALARS: usize = 50;

/// ユーザーが任意に設定する表示名（1..=50 Unicode スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct DisplayName(String);

impl DisplayName {
    /// 外部入力文字列から `DisplayName` を生成する（Trim + NFC 適用）。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String =
            normalize_single_line_text(raw, "display_name", DISPLAY_NAME_MAX_SCALARS)?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `DisplayName` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_single_line_text(
            raw,
            source_location,
            field,
            DISPLAY_NAME_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DisplayName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for DisplayName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayName, DISPLAY_NAME_MAX_SCALARS};
    use crate::error::DataIntegrityError;

    /// DisplayName の 1〜50 スカラー値境界と Trim + NFC 正規化を検証すること
    #[test]
    fn enforces_1_to_50_boundary_and_trim_nfc() {
        let exact_max: String = "あ".repeat(DISPLAY_NAME_MAX_SCALARS);
        let ok: DisplayName = DisplayName::from_input(&exact_max).expect("50 scalars");
        assert_eq!(ok.as_str().chars().count(), 50);

        let over_max: String = "あ".repeat(DISPLAY_NAME_MAX_SCALARS + 1);
        assert!(DisplayName::from_input(&over_max).is_err());

        // NFD（か + 濁点）を NFC（が）へ正規化し前後空白を除去すること。
        let nfd_with_spaces: &str = "  か\u{3099}ーでん  ";
        let normalized: DisplayName = DisplayName::from_input(nfd_with_spaces).expect("valid");
        assert_eq!(normalized.as_str(), "がーでん");
    }

    /// DisplayName の空文字・空白のみ・改行・制御文字・NUL を拒否すること
    #[test]
    fn rejects_empty_whitespace_and_control_characters() {
        for invalid in ["", "   \t  ", "line1\nline2", "a\0b", "a\tb", "a\x1fb"] {
            assert!(
                DisplayName::from_input(invalid).is_err(),
                "expected rejection for {invalid:?}"
            );
        }
    }

    /// DB 読込時に未 Trim や NFD 値を自動修復せず DataIntegrityError で拒否すること
    #[test]
    fn rejects_unnormalized_persisted_values_without_repair() {
        let valid: DisplayName =
            DisplayName::from_db_str("がーでん", "users", "display_name").expect("valid db value");
        assert_eq!(valid.as_str(), "がーでん");

        for corrupted in [" Alice", "Alice ", "か\u{3099}", "", "a\nb"] {
            let err: DataIntegrityError =
                DisplayName::from_db_str(corrupted, "users", "display_name")
                    .expect_err("corrupted must fail");
            assert_eq!(err.source_location, "users");
            assert_eq!(err.field, "display_name");
        }
    }
}
