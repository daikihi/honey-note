//! 複数行自由記述テキスト（`BottleMemoBody`）。
//!
//! 不変条件（Invariants、Phase 2 合意）:
//! - `\n`（入力時 `\r\n` -> `\n` 正規化）と `\t` を許容し、NUL（`\0`）およびその他制御文字を拒否する。
//! - 前後空白 Trim + Unicode NFC 正規化済み、1〜10,000 Unicode スカラー値。
//! - DB 読込時は自動 Trim・自動 NFC・自動改行変換を行わず、違反は `DataIntegrityError` として検出する。

use crate::domain::values::text::{
    normalize_multiline_text, validate_persisted_multiline_text, DEFAULT_MULTILINE_MAX_SCALARS,
};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `honey_bottle_memos.body` や複数行メモに用いる値オブジェクト（1..=10,000 Unicode スカラー値）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct BottleMemoBody(String);

impl BottleMemoBody {
    /// 外部入力文字列から `BottleMemoBody` を生成する（`\r\n`→`\n`・Trim + NFC 適用）。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        let normalized: String =
            normalize_multiline_text(raw, "body", DEFAULT_MULTILINE_MAX_SCALARS)?;
        Ok(Self(normalized))
    }

    /// DB 保存値から自動修復なしで `BottleMemoBody` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let validated: String = validate_persisted_multiline_text(
            raw,
            source_location,
            field,
            DEFAULT_MULTILINE_MAX_SCALARS,
        )?;
        Ok(Self(validated))
    }

    /// 内部の正規化済み文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BottleMemoBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for BottleMemoBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::BottleMemoBody;
    use crate::domain::values::text::DEFAULT_MULTILINE_MAX_SCALARS;

    /// BottleMemoBody の複数行正規化・10,000 スカラー値上限・DB 未正規化改行拒否を検証すること
    #[test]
    fn enforces_multiline_rules_and_10000_scalar_limit() {
        let memo: BottleMemoBody =
            BottleMemoBody::from_input(" 1行目\r\n\t2行目 ").expect("valid multiline");
        assert_eq!(memo.as_str(), "1行目\n\t2行目");

        let exact_max: String = "あ".repeat(DEFAULT_MULTILINE_MAX_SCALARS);
        assert!(BottleMemoBody::from_input(&exact_max).is_ok());

        let over_max: String = "あ".repeat(DEFAULT_MULTILINE_MAX_SCALARS + 1);
        assert!(BottleMemoBody::from_input(&over_max).is_err());

        assert!(BottleMemoBody::from_db_str("1行目\r\n2行目", "honey_bottle_memos", "body").is_err());
    }
}
