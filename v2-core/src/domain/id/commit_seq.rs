//! HoneyNote 全体の論理クロック識別子（`CommitSeq`）。
//!
//! 不変条件（Invariants）:
//! - 書き込み Transaction 1 件につき 1 つ採番される正の整数（`u64 >= 1`）。
//! - SQLite の `INTEGER`（`i64`）へ変換する際、`i64::MAX` を超過した場合は
//!   黙ってラップせず `DaoConversionError` を返す。
//! - DB 読込時の `<= 0` は `DataIntegrityError` として拒否する。

use crate::error::{DaoConversionError, DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// `db_transactions.commit_seq` に対応する単調増加の論理クロック（`u64 >= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CommitSeq(u64);

impl CommitSeq {
    /// `u64` から `CommitSeq` を生成する（`0` は `DomainValidationError`）。
    pub fn new(raw: u64) -> Result<Self, DomainValidationError> {
        if raw == 0 {
            return Err(DomainValidationError::new(
                "commit_seq",
                "INVALID_COMMIT_SEQ",
                "commit_seq must be >= 1",
            ));
        }
        Ok(Self(raw))
    }

    /// SQLite の `INTEGER`（`i64`）へ変換する（`i64::MAX` 超過は `DaoConversionError`）。
    pub fn to_db_i64(self) -> Result<i64, DaoConversionError> {
        i64::try_from(self.0).map_err(|_| {
            DaoConversionError::new(
                "commit_seq",
                "i64",
                format!("commit_seq {} exceeds i64::MAX", self.0),
            )
        })
    }

    /// DB カラム値から `CommitSeq` を復元する（`<= 0` は `DataIntegrityError`）。
    pub fn from_db_i64(
        raw: i64,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        if raw < 1 {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                format!("persisted commit_seq must be >= 1, got {raw}"),
            ));
        }
        Ok(Self(raw as u64))
    }

    /// 内部の `u64` 値を返す。
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for CommitSeq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for CommitSeq {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: u64 = u64::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::CommitSeq;
    use crate::error::{DaoConversionError, DataIntegrityError};

    /// CommitSeq の 0 拒否・i64::MAX 超過時の DaoConversionError・DB 0 以下の DataIntegrityError を検証すること
    #[test]
    fn validates_commit_seq_bounds_and_i64_overflow() {
        let seq: CommitSeq = CommitSeq::new(1).expect("valid commit seq");
        assert_eq!(seq.as_u64(), 1);
        assert_eq!(seq.to_db_i64().expect("fits in i64"), 1_i64);
        assert!(CommitSeq::new(0).is_err());

        let too_large: CommitSeq =
            CommitSeq::new((i64::MAX as u64) + 1).expect("valid u64 commit seq");
        let overflow: DaoConversionError =
            too_large.to_db_i64().expect_err("must fail i64 conversion");
        assert_eq!(overflow.field, "commit_seq");
        assert_eq!(overflow.target_type, "i64");

        let db_err: DataIntegrityError =
            CommitSeq::from_db_i64(0, "db_transactions", "commit_seq").expect_err("0 must fail");
        assert_eq!(db_err.field, "commit_seq");
    }
}
