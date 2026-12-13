//! 結晶の質感（`CrystalTexture`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`smooth` / `creamy` / `grainy` / `hard`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における結晶の質感 enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrystalTexture {
    Smooth,
    Creamy,
    Grainy,
    Hard,
}

impl CrystalTexture {
    /// 外部入力文字列から `CrystalTexture` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "crystal_texture",
                "INVALID_ENUM_VALUE",
                format!("unknown crystal_texture value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `CrystalTexture` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted crystal_texture value: '{raw}'"),
            )
        })
    }

    /// 正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Creamy => "creamy",
            Self::Grainy => "grainy",
            Self::Hard => "hard",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::Smooth => "なめらか（微細）",
            Self::Creamy => "クリーミー",
            Self::Grainy => "ざらざら",
            Self::Hard => "硬い・シャリシャリ",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "smooth" => Some(Self::Smooth),
            "creamy" => Some(Self::Creamy),
            "grainy" => Some(Self::Grainy),
            "hard" => Some(Self::Hard),
            _ => None,
        }
    }
}

impl fmt::Display for CrystalTexture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::CrystalTexture;

    /// 結晶の質感（CrystalTexture）の既知 raw 値全件の Round-trip および未知値拒否を検証すること
    #[test]
    fn round_trips_all_known_crystal_textures() {
        let all: [CrystalTexture; 4] = [
            CrystalTexture::Smooth,
            CrystalTexture::Creamy,
            CrystalTexture::Grainy,
            CrystalTexture::Hard,
        ];
        for v in all {
            assert_eq!(CrystalTexture::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                CrystalTexture::from_db_str(v.as_str(), "honey_observations", "crystal_texture")
                    .expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(CrystalTexture::from_input("sandy").is_err());
    }
}
