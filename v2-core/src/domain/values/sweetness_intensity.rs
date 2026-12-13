//! 甘さの強さ（`SweetnessIntensity`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`very_light` / `light` / `moderate` / `strong` / `very_strong`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における甘さの強さ enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweetnessIntensity {
    VeryLight,
    Light,
    Moderate,
    Strong,
    VeryStrong,
}

impl SweetnessIntensity {
    /// 外部入力文字列から `SweetnessIntensity` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "sweetness_intensity",
                "INVALID_ENUM_VALUE",
                format!("unknown sweetness_intensity value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `SweetnessIntensity` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted sweetness_intensity value: '{raw}'"),
            )
        })
    }

    /// 正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VeryLight => "very_light",
            Self::Light => "light",
            Self::Moderate => "moderate",
            Self::Strong => "strong",
            Self::VeryStrong => "very_strong",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::VeryLight => "ほとんど甘くない",
            Self::Light => "控えめ",
            Self::Moderate => "ちょうどよい",
            Self::Strong => "かなり甘い",
            Self::VeryStrong => "喉を突くような甘さ",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "very_light" => Some(Self::VeryLight),
            "light" => Some(Self::Light),
            "moderate" => Some(Self::Moderate),
            "strong" => Some(Self::Strong),
            "very_strong" => Some(Self::VeryStrong),
            _ => None,
        }
    }
}

impl fmt::Display for SweetnessIntensity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::SweetnessIntensity;

    /// 甘さの強さ（SweetnessIntensity）の既知 raw 値全件の Round-trip および未知値拒否を検証すること
    #[test]
    fn round_trips_all_known_sweetness_intensities() {
        let all: [SweetnessIntensity; 5] = [
            SweetnessIntensity::VeryLight,
            SweetnessIntensity::Light,
            SweetnessIntensity::Moderate,
            SweetnessIntensity::Strong,
            SweetnessIntensity::VeryStrong,
        ];
        for v in all {
            assert_eq!(SweetnessIntensity::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                SweetnessIntensity::from_db_str(
                    v.as_str(),
                    "honey_observations",
                    "sweetness_intensity"
                )
                .expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(SweetnessIntensity::from_input("unknown").is_err());
    }
}
