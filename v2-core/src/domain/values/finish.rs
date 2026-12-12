//! 余韻（`Finish`）。
//!
//! 不変条件（Invariant）:
//! - 既存 v1 の既知 raw 値（`clean` / `gentle` / `long` / `distinctive`）のみ許容する。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use std::fmt;

/// 観察における余韻 enum。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    Clean,
    Gentle,
    Long,
    Distinctive,
}

impl Finish {
    /// 外部入力文字列から `Finish` を厳格にパースする。
    pub fn from_input(raw: &str) -> Result<Self, DomainValidationError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DomainValidationError::new(
                "finish",
                "INVALID_ENUM_VALUE",
                format!("unknown finish value: '{raw}'"),
            )
        })
    }

    /// DB 保存値から自動修復なしで `Finish` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        Self::parse_raw(raw).ok_or_else(|| {
            DataIntegrityError::new(
                source_location,
                field,
                format!("unknown persisted finish value: '{raw}'"),
            )
        })
    }

    /// 正規 raw 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Gentle => "gentle",
            Self::Long => "long",
            Self::Distinctive => "distinctive",
        }
    }

    /// 日本語表示ラベルを返す。
    pub const fn label_jp(self) -> &'static str {
        match self {
            Self::Clean => "すっきり消える",
            Self::Gentle => "やさしく残る",
            Self::Long => "余韻が長い",
            Self::Distinctive => "個性的な余韻",
        }
    }

    fn parse_raw(raw: &str) -> Option<Self> {
        match raw {
            "clean" => Some(Self::Clean),
            "gentle" => Some(Self::Gentle),
            "long" => Some(Self::Long),
            "distinctive" => Some(Self::Distinctive),
            _ => None,
        }
    }
}

impl fmt::Display for Finish {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::Finish;

    /// 余韻（Finish）の既知 raw 値全件の Round-trip および未知値拒否を検証すること
    #[test]
    fn round_trips_all_known_finishes() {
        let all: [Finish; 4] = [
            Finish::Clean,
            Finish::Gentle,
            Finish::Long,
            Finish::Distinctive,
        ];
        for v in all {
            assert_eq!(Finish::from_input(v.as_str()).expect("input"), v);
            assert_eq!(
                Finish::from_db_str(v.as_str(), "honey_observations", "finish").expect("db"),
                v
            );
            assert!(!v.label_jp().is_empty());
        }
        assert!(Finish::from_input("short").is_err());
    }
}
