//! 口当たり（`Mouthfeel`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`light` / `moderate` / `thick` / `very_thick`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における口当たり enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mouthfeel {
    Light,
    Moderate,
    Thick,
    VeryThick,
}

impl Mouthfeel {
    /// 外部入力文字列から `Mouthfeel` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "mouthfeel",
                "INVALID_ENUM_VALUE",
                format!("unknown mouthfeel value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `Mouthfeel` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted mouthfeel value: '{raw}'"),
            )
        })
    }

    /// 正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Moderate => "moderate",
            Self::Thick => "thick",
            Self::VeryThick => "very_thick",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::Light => "さらっとしている",
            Self::Moderate => "なめらか",
            Self::Thick => "とろみがある",
            Self::VeryThick => "かなり重たい",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "light" => Some(Self::Light),
            "moderate" => Some(Self::Moderate),
            "thick" => Some(Self::Thick),
            "very_thick" => Some(Self::VeryThick),
            _ => None,
        }
    }
}

impl fmt::Display for Mouthfeel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::Mouthfeel;

    /// 口当たり（Mouthfeel）の既知 raw 値全件の Round-trip および未知値拒否を検証すること
    #[test]
    fn round_trips_all_known_mouthfeels() {
        let all: [Mouthfeel; 4] = [
            Mouthfeel::Light,
            Mouthfeel::Moderate,
            Mouthfeel::Thick,
            Mouthfeel::VeryThick,
        ];
        for v in all {
            assert_eq!(Mouthfeel::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                Mouthfeel::from_db_str(v.as_str(), "honey_observations", "mouthfeel").expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(Mouthfeel::from_input("heavy").is_err());
    }
}
