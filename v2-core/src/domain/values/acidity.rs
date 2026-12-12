//! 酸味の強さ（`Acidity`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`none` / `light` / `moderate` / `strong`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における酸味の強さ enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acidity {
    None,
    Light,
    Moderate,
    Strong,
}

impl Acidity {
    /// 外部入力文字列から `Acidity` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "acidity",
                "INVALID_ENUM_VALUE",
                format!("unknown acidity value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `Acidity` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted acidity value: '{raw}'"),
            )
        })
    }

    /// 正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Light => "light",
            Self::Moderate => "moderate",
            Self::Strong => "strong",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::None => "ほぼ感じない",
            Self::Light => "わずかに感じる",
            Self::Moderate => "はっきり感じる",
            Self::Strong => "強く感じる",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "none" => Some(Self::None),
            "light" => Some(Self::Light),
            "moderate" => Some(Self::Moderate),
            "strong" => Some(Self::Strong),
            _ => None,
        }
    }
}

impl fmt::Display for Acidity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::Acidity;

    /// 酸味（Acidity）の既知 raw 値全件の Round-trip および未知値拒否を検証すること
    #[test]
    fn round_trips_all_known_acidities() {
        let all: [Acidity; 4] = [
            Acidity::None,
            Acidity::Light,
            Acidity::Moderate,
            Acidity::Strong,
        ];
        for v in all {
            assert_eq!(Acidity::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                Acidity::from_db_str(v.as_str(), "honey_observations", "acidity").expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(Acidity::from_input("sour").is_err());
    }
}
