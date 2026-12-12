//! 購入場所（`PurchasePlace`）。
//!
//! 不変条件（Invariants、設計仕様 §3.1）:
//! - Trim + Unicode NFC 正規化済みの単一行文字列。
//! - 1〜2048 Unicode スカラー値（未指定は呼び出し側で `Option<PurchasePlace>::None` とし、空文字へ変換しない）。

use crate::domain::values::text::{
    normalize_single_line_text, validate_persisted_single_line_text,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 購入場所の最大 Unicode スカラー値数。
pub const PURCHASE_PLACE_MAX_SCALARS: usize = 2048;

/// 蜂蜜ボトルの購入店舗・場所・経路を表す値オブジェクト（1..=2048 Unicode スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct PurchasePlace(String);

impl PurchasePlace {
    /// 外部入力文字列から `PurchasePlace` を生成する（Trim + NFC 適用）。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String =
            normalize_single_line_text(raw, "purchase_place", PURCHASE_PLACE_MAX_SCALARS)?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `PurchasePlace` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_single_line_text(
            raw,
            source_location,
            field,
            PURCHASE_PLACE_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PurchasePlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PurchasePlace {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{PurchasePlace, PURCHASE_PLACE_MAX_SCALARS};

    /// PurchasePlace の 1〜2048 Unicode スカラー値境界と空白のみ拒否を検証すること
    #[test]
    fn enforces_1_to_2048_unicode_scalar_boundary() {
        let exact_max: String = "店".repeat(PURCHASE_PLACE_MAX_SCALARS);
        let ok: PurchasePlace = PurchasePlace::from_input(&exact_max).expect("2048 scalars");
        assert_eq!(ok.as_str().chars().count(), 2048);

        let over_max: String = "店".repeat(PURCHASE_PLACE_MAX_SCALARS + 1);
        assert!(PurchasePlace::from_input(&over_max).is_err());
        assert!(PurchasePlace::from_input("   ").is_err());
    }
}
