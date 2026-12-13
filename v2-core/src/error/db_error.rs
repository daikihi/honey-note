//! データベース層のエラー型および SQLite 数値エラーコード抽出。
//!
//! 責務:
//! - `sqlx::Error` を制約違反（`DbConstraintError`）・読込失敗（`DbReadError`）・
//!   運用障害（`DbOperationError`）へ分類するためのデータ型を提供する。
//! - SQLite の基本エラーコード（下位 8 bit）と拡張エラーコードを可能な限りそのまま保持する。
//! - SQLite が決定的に返さない制約名などを推測で捏造しない。

use serde::{Deserialize, Serialize};
use sqlx::error::{DatabaseError, ErrorKind};
use thiserror::Error;

/// SQLite の基本コード（`extended & 0xFF`）および拡張数値エラーコード。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SqliteErrorCode {
    /// 基本エラーコード（例: `19` = `SQLITE_CONSTRAINT`, `20` = `SQLITE_MISMATCH`, `5` = `SQLITE_BUSY`）。
    pub primary_code: i32,
    /// 拡張エラーコード（例: `2067` = `SQLITE_CONSTRAINT_UNIQUE`, `3091` = `SQLITE_CONSTRAINT_DATATYPE`）。
    pub extended_code: i32,
}

impl SqliteErrorCode {
    /// `SQLITE_BUSY` の基本コード。
    pub const SQLITE_BUSY: i32 = 5;
    /// `SQLITE_LOCKED` の基本コード。
    pub const SQLITE_LOCKED: i32 = 6;
    /// `SQLITE_CONSTRAINT` の基本コード。
    pub const SQLITE_CONSTRAINT: i32 = 19;
    /// `SQLITE_MISMATCH` の基本コード（`INTEGER PRIMARY KEY` への非整数挿入等）。
    pub const SQLITE_MISMATCH: i32 = 20;
    /// `SQLITE_CONSTRAINT_DATATYPE` の拡張コード（`STRICT` テーブルの型違反）。
    pub const SQLITE_CONSTRAINT_DATATYPE: i32 = 3091;

    /// `sqlx::error::DatabaseError::code()` が返す数値文字列を解析する。
    pub fn from_code_str(raw: &str) -> Option<Self> {
        let extended_code: i32 = raw.parse::<i32>().ok()?;
        Some(Self {
            primary_code: extended_code & 0xFF,
            extended_code,
        })
    }

    /// ロック競合（`SQLITE_BUSY` / `SQLITE_LOCKED`）かどうかを返す。
    pub const fn is_busy(self) -> bool {
        self.primary_code == Self::SQLITE_BUSY || self.primary_code == Self::SQLITE_LOCKED
    }

    /// 制約違反（`SQLITE_CONSTRAINT`）または型不一致（`SQLITE_MISMATCH`）かどうかを返す。
    pub const fn is_constraint(self) -> bool {
        self.primary_code == Self::SQLITE_CONSTRAINT || self.primary_code == Self::SQLITE_MISMATCH
    }

    /// `STRICT` 型違反（`3091`）または `INTEGER PRIMARY KEY` 型不一致（`20`）かどうかを返す。
    pub const fn is_datatype_mismatch(self) -> bool {
        self.extended_code == Self::SQLITE_CONSTRAINT_DATATYPE
            || self.primary_code == Self::SQLITE_MISMATCH
    }
}

/// ドライバ報告メタデータに基づく DB 制約違反の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbConstraintKind {
    Unique,
    ForeignKey,
    NotNull,
    Check,
    DatatypeMismatch,
    Other,
}

impl From<ErrorKind> for DbConstraintKind {
    fn from(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::UniqueViolation => Self::Unique,
            ErrorKind::ForeignKeyViolation => Self::ForeignKey,
            ErrorKind::NotNullViolation => Self::NotNull,
            ErrorKind::CheckViolation => Self::Check,
            _ => Self::Other,
        }
    }
}

/// DB 制約違反エラー（UNIQUE / FK / CHECK / NOT NULL / STRICT 型違反など）。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("db constraint error ({kind:?}, code={sqlite_code:?}): {message}")]
pub struct DbConstraintError {
    pub kind: DbConstraintKind,
    /// SQLite の元エラーコード（取得不能時は `None`）。
    pub sqlite_code: Option<SqliteErrorCode>,
    /// ドライバが決定的に返した制約名（不明時は推測せず `None`）。
    pub constraint_name: Option<String>,
    pub message: String,
}

/// DB 運用エラー（接続失敗・BUSY/LOCKED・I/O・マイグレーション失敗・SQL 構文エラー等）。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("db operation error (busy={is_busy}, code={sqlite_code:?}): {message}")]
pub struct DbOperationError {
    pub sqlite_code: Option<SqliteErrorCode>,
    pub is_busy: bool,
    pub message: String,
}

/// DB 読込・デコード失敗の具体的な原因種別（行不在とデコード失敗を文字列解析なしで区別する）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbReadErrorKind {
    RowNotFound,
    Decode,
    ColumnNotFound,
    ColumnIndexOutOfBounds,
    Other,
}

/// DB 行読込・デコードエラー（カラム欠落・型デコード不能・期待行不在等）。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("db read error ({kind:?}): {message}")]
pub struct DbReadError {
    pub kind: DbReadErrorKind,
    pub message: String,
}

/// `sqlx::error::DatabaseError` から推測なしで `SqliteErrorCode` を抽出する。
pub fn extract_sqlite_code(db_err: &dyn DatabaseError) -> Option<SqliteErrorCode> {
    db_err
        .code()
        .as_deref()
        .and_then(SqliteErrorCode::from_code_str)
}

#[cfg(test)]
mod tests {
    use super::{DbConstraintKind, SqliteErrorCode};
    use sqlx::error::ErrorKind;

    /// SQLITE_CONSTRAINT_UNIQUE（2067）から基本コード 19 と拡張コード 2067 を抽出できること
    #[test]
    fn extracts_primary_and_extended_codes_for_unique_constraint() {
        let code: SqliteErrorCode = SqliteErrorCode::from_code_str("2067").expect("parse 2067");
        assert_eq!(code.extended_code, 2067);
        assert_eq!(code.primary_code, SqliteErrorCode::SQLITE_CONSTRAINT);
        assert!(code.is_constraint());
        assert!(!code.is_busy());
    }

    /// FK・CHECK・NOT NULL・BUSY・STRICT 型違反（3091）・MISMATCH（20）の各コードを正しく判定できること
    #[test]
    fn extracts_primary_and_extended_codes_for_fk_check_notnull_busy_and_mismatch() {
        let fk: SqliteErrorCode = SqliteErrorCode::from_code_str("787").expect("parse 787");
        assert_eq!(fk.primary_code, 19);
        assert!(fk.is_constraint());

        let check: SqliteErrorCode = SqliteErrorCode::from_code_str("275").expect("parse 275");
        assert_eq!(check.primary_code, 19);
        assert!(check.is_constraint());

        let not_null: SqliteErrorCode = SqliteErrorCode::from_code_str("1299").expect("parse 1299");
        assert_eq!(not_null.primary_code, 19);
        assert!(not_null.is_constraint());

        let busy_recovery: SqliteErrorCode =
            SqliteErrorCode::from_code_str("261").expect("parse 261");
        assert_eq!(busy_recovery.primary_code, SqliteErrorCode::SQLITE_BUSY);
        assert!(busy_recovery.is_busy());
        assert!(!busy_recovery.is_constraint());

        let strict_datatype: SqliteErrorCode =
            SqliteErrorCode::from_code_str("3091").expect("parse 3091");
        assert_eq!(
            strict_datatype.primary_code,
            SqliteErrorCode::SQLITE_CONSTRAINT
        );
        assert!(strict_datatype.is_constraint());
        assert!(strict_datatype.is_datatype_mismatch());

        let rowid_mismatch: SqliteErrorCode =
            SqliteErrorCode::from_code_str("20").expect("parse 20");
        assert_eq!(
            rowid_mismatch.primary_code,
            SqliteErrorCode::SQLITE_MISMATCH
        );
        assert!(rowid_mismatch.is_constraint());
        assert!(rowid_mismatch.is_datatype_mismatch());
    }

    /// 数値でないエラーコード文字列を None として扱うこと
    #[test]
    fn rejects_non_numeric_code_string() {
        assert!(SqliteErrorCode::from_code_str("SQLITE_BUSY").is_none());
        assert!(SqliteErrorCode::from_code_str("").is_none());
    }

    /// sqlx の ErrorKind が適切な DbConstraintKind へ変換されること
    #[test]
    fn maps_sqlx_error_kind_to_constraint_kind() {
        assert_eq!(
            DbConstraintKind::from(ErrorKind::UniqueViolation),
            DbConstraintKind::Unique
        );
        assert_eq!(
            DbConstraintKind::from(ErrorKind::ForeignKeyViolation),
            DbConstraintKind::ForeignKey
        );
        assert_eq!(
            DbConstraintKind::from(ErrorKind::NotNullViolation),
            DbConstraintKind::NotNull
        );
        assert_eq!(
            DbConstraintKind::from(ErrorKind::CheckViolation),
            DbConstraintKind::Check
        );
        assert_eq!(
            DbConstraintKind::from(ErrorKind::Other),
            DbConstraintKind::Other
        );
    }
}
