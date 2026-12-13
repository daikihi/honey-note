//! ユーザー任意管理番号（`UserManagementNumber`）。
//!
//! 不変条件（Invariants、設計仕様 §3.1・§4）:
//! - Trim + Unicode NFC 正規化済みの単一行文字列（1〜256 Unicode スカラー値）。
//! - 等価比較および UNIQUE 制約比較は正規化後文字列のバイナリ比較とし、大文字/小文字を畳み込まない。

use crate::domain::values::text::{
    normalize_single_line_text, validate_persisted_single_line_text,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// ユーザー任意管理番号の最大 Unicode スカラー値数。
pub const USER_MANAGEMENT_NUMBER_MAX_SCALARS: usize = 256;

/// ユーザーが任意に設定・編集する手動管理番号（1..=256 Unicode スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct UserManagementNumber(String);

impl UserManagementNumber {
    /// 外部入力文字列から `UserManagementNumber` を生成する（Trim + NFC 適用）。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String = normalize_single_line_text(
            raw,
            "user_management_number",
            USER_MANAGEMENT_NUMBER_MAX_SCALARS,
        )?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `UserManagementNumber` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_single_line_text(
            raw,
            source_location,
            field,
            USER_MANAGEMENT_NUMBER_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for UserManagementNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for UserManagementNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{UserManagementNumber, USER_MANAGEMENT_NUMBER_MAX_SCALARS};

    /// UserManagementNumber の 1〜256 境界および大文字/小文字の区別を検証すること
    #[test]
    fn enforces_1_to_256_boundary_and_case_sensitivity() {
        let exact_max: String = "A".repeat(USER_MANAGEMENT_NUMBER_MAX_SCALARS);
        let ok: UserManagementNumber =
            UserManagementNumber::from_input(&exact_max).expect("256 scalars");
        assert_eq!(ok.as_str().chars().count(), 256);

        let over_max: String = "A".repeat(USER_MANAGEMENT_NUMBER_MAX_SCALARS + 1);
        assert!(UserManagementNumber::from_input(&over_max).is_err());

        let upper: UserManagementNumber =
            UserManagementNumber::from_input("BOX-01").expect("valid");
        let lower: UserManagementNumber =
            UserManagementNumber::from_input("box-01").expect("valid");
        assert_ne!(upper, lower);
    }
}
