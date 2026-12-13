//! 結晶化の度合い（`CrystallizationLevel`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`liquid` / `slightly` / `partial` / `mostly` / `solid`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における結晶化の度合い enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrystallizationLevel {
    Liquid,
    Slightly,
    Partial,
    Mostly,
    Solid,
}

impl CrystallizationLevel {
    /// 外部入力文字列から `CrystallizationLevel` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "crystallization_level",
                "INVALID_ENUM_VALUE",
                format!("unknown crystallization_level value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `CrystallizationLevel` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted crystallization_level value: '{raw}'"),
            )
        })
    }

    /// 正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Liquid => "liquid",
            Self::Slightly => "slightly",
            Self::Partial => "partial",
            Self::Mostly => "mostly",
            Self::Solid => "solid",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::Liquid => "完全に液状",
            Self::Slightly => "うっすら結晶化",
            Self::Partial => "部分的に結晶化",
            Self::Mostly => "ほぼ結晶化",
            Self::Solid => "完全に結晶化",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "liquid" => Some(Self::Liquid),
            "slightly" => Some(Self::Slightly),
            "partial" => Some(Self::Partial),
            "mostly" => Some(Self::Mostly),
            "solid" => Some(Self::Solid),
            _ => None,
        }
    }
}

impl fmt::Display for CrystallizationLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::CrystallizationLevel;

    /// 結晶化度合い（CrystallizationLevel）の既知 raw 値全件の Round-trip および未知値拒否を検証すること
    #[test]
    fn round_trips_all_known_crystallization_levels() {
        let all: [CrystallizationLevel; 5] = [
            CrystallizationLevel::Liquid,
            CrystallizationLevel::Slightly,
            CrystallizationLevel::Partial,
            CrystallizationLevel::Mostly,
            CrystallizationLevel::Solid,
        ];
        for v in all {
            assert_eq!(CrystallizationLevel::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                CrystallizationLevel::from_db_str(
                    v.as_str(),
                    "honey_observations",
                    "crystallization_level"
                )
                .expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(CrystallizationLevel::from_input("frozen").is_err());
    }
}
