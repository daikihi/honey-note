//! 香りの強さ（`AromaIntensity`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`very_light` / `light` / `moderate` / `strong` / `distinctive`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における香りの強さ enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AromaIntensity {
    VeryLight,
    Light,
    Moderate,
    Strong,
    Distinctive,
}

impl AromaIntensity {
    /// 外部入力文字列から `AromaIntensity` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "aroma_intensity",
                "INVALID_ENUM_VALUE",
                format!("unknown aroma_intensity value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `AromaIntensity` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted aroma_intensity value: '{raw}'"),
            )
        })
    }

    /// DB 保存・API 通信用の正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VeryLight => "very_light",
            Self::Light => "light",
            Self::Moderate => "moderate",
            Self::Strong => "strong",
            Self::Distinctive => "distinctive",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::VeryLight => "ほとんど感じない",
            Self::Light => "やさしい",
            Self::Moderate => "はっきり",
            Self::Strong => "強い",
            Self::Distinctive => "とても個性的",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "very_light" => Some(Self::VeryLight),
            "light" => Some(Self::Light),
            "moderate" => Some(Self::Moderate),
            "strong" => Some(Self::Strong),
            "distinctive" => Some(Self::Distinctive),
            _ => None,
        }
    }
}

impl fmt::Display for AromaIntensity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::AromaIntensity;

    /// 香りの強さ（AromaIntensity）の既知 raw 値全件の Round-trip および未知・未 Trim 値拒否を検証すること
    #[test]
    fn round_trips_all_known_aroma_intensities_and_rejects_unknown() {
        let all: [AromaIntensity; 5] = [
            AromaIntensity::VeryLight,
            AromaIntensity::Light,
            AromaIntensity::Moderate,
            AromaIntensity::Strong,
            AromaIntensity::Distinctive,
        ];
        for v in all {
            assert_eq!(AromaIntensity::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                AromaIntensity::from_db_str(v.as_str(), "honey_observations", "aroma_intensity")
                    .expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(AromaIntensity::from_input("very_strong").is_err());
        assert!(AromaIntensity::from_db_str(" light", "honey_observations", "aroma_intensity").is_err());
    }
}
