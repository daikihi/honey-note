//! 都道府県マスター識別子（`PrefectureId`）。
//!
//! 不変条件（Invariant）:
//! - 正の整数（`>= 1`）のみ許容する（上限件数は将来変更に備えハードコードしない）。

use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `prefectures.id` に対応する都道府県識別子（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct PrefectureId(i64);

impl PrefectureId {
    /// 外部入力から `PrefectureId` を生成する（`<= 0` は `DomainValidationError`）。
    pub fn new(raw: i64) -> Result<Self, DomainValidationError> {
        if raw < 1 {
            return Err(DomainValidationError::new(
                "prefecture_id",
                "INVALID_ID",
                "prefecture_id must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// DB カラム値から `PrefectureId` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted prefecture_id must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw))
    }

    /// 内部の `i64` 値を返す。
    pub const fn as_i64(self) -> i64 {
        self.0
    }
}

impl fmt::Display for PrefectureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for PrefectureId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: i64 = i64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::PrefectureId;

    /// PrefectureId が上限 47 に縛られず正整数を受理し、0 以下を拒否すること
    #[test]
    fn validates_positive_prefecture_id_without_hardcoded_upper_bound() {
        let tokyo: PrefectureId = PrefectureId::new(13).expect("valid prefecture id");
        assert_eq!(tokyo.as_i64(), 13);
        let extended: PrefectureId = PrefectureId::new(48).expect("future prefecture id allowed");
        assert_eq!(extended.as_i64(), 48);
        assert!(PrefectureId::new(0).is_err());
        assert!(PrefectureId::from_db_i64(0, "prefectures", "id").is_err());
    }
}
