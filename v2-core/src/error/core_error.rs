//! `v2-core` 全レイヤーを横断して伝播する統合エラー型（`CoreError`）。
//!
//! 責務:
//! - 各種細粒度エラーを単一 enum へ統合し、`ErrorCode` への一意な対応付けを提供する。
//! - `sqlx::Error` を SQLite の元数値コード（基本・拡張）を欠落させず適切に分類する。

use crate::error::authorization_error::AuthorizationError;
use crate::error::conflict_error::ConflictError;
use crate::error::dao_conversion::DaoConversionError;
use crate::error::data_integrity::DataIntegrityError;
use crate::error::db_error::{
    extract_sqlite_code, DbConstraintError, DbConstraintKind, DbOperationError, DbReadError,
    DbReadErrorKind, SqliteErrorCode,
};
use crate::error::domain_validation::DomainValidationError;
use crate::error::error_code::ErrorCode;
use crate::error::journal_error::JournalError;
use crate::error::not_found_error::NotFoundError;
use crate::error::transaction_error::TransactionError;
use sqlx::error::ErrorKind;
use thiserror::Error;

/// `v2-core` 全体で返却する統合エラー型。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CoreError {
    #[error(transparent)]
    Authorization(#[from] AuthorizationError),

    #[error(transparent)]
    NotFound(#[from] NotFoundError),

    #[error(transparent)]
    Conflict(#[from] ConflictError),

    #[error(transparent)]
    DomainValidation(#[from] DomainValidationError),

    #[error(transparent)]
    DaoConversion(#[from] DaoConversionError),

    #[error(transparent)]
    DbConstraint(#[from] DbConstraintError),

    #[error(transparent)]
    DbOperation(#[from] DbOperationError),

    #[error(transparent)]
    DbRead(#[from] DbReadError),

    #[error(transparent)]
    DataIntegrity(#[from] DataIntegrityError),

    #[error(transparent)]
    Journal(#[from] JournalError),

    #[error(transparent)]
    Transaction(#[from] TransactionError),
}

impl CoreError {
    /// このエラーに対応する安定エラーコード（`ErrorCode`）を返す。
    pub const fn error_code(&self) -> ErrorCode {
        match self {
            Self::Authorization(_) => ErrorCode::AuthorizationError,
            Self::NotFound(_) => ErrorCode::NotFoundError,
            Self::Conflict(_) => ErrorCode::ConflictError,
            Self::DomainValidation(_) => ErrorCode::DomainValidationError,
            Self::DaoConversion(_) => ErrorCode::DaoConversionError,
            Self::DbConstraint(_) => ErrorCode::DbConstraintError,
            Self::DbOperation(_) => ErrorCode::DbOperationError,
            Self::DbRead(_) => ErrorCode::DbReadError,
            Self::DataIntegrity(_) => ErrorCode::DataIntegrityError,
            Self::Journal(_) => ErrorCode::JournalError,
            Self::Transaction(_) => ErrorCode::TransactionError,
        }
    }

    /// 生の `sqlx::Error` を `DbConstraint` / `DbRead` / `DbOperation` へ分類する。
    ///
    /// SQLite の数値エラーコード（基本・拡張）を可能な限り保持し、
    /// ドライバから確実に得られない制約名などは推測で補完しない。
    pub fn from_sqlx(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::Database(db_err) => {
                let sqlite_code: Option<SqliteErrorCode> = extract_sqlite_code(db_err.as_ref());
                let kind: ErrorKind = db_err.kind();
                let is_constraint_kind: bool = matches!(
                    kind,
                    ErrorKind::UniqueViolation
                        | ErrorKind::ForeignKeyViolation
                        | ErrorKind::NotNullViolation
                        | ErrorKind::CheckViolation
                );
                let is_constraint_code: bool =
                    sqlite_code.is_some_and(SqliteErrorCode::is_constraint);

                if is_constraint_kind || is_constraint_code {
                    let constraint_kind: DbConstraintKind =
                        if sqlite_code.is_some_and(SqliteErrorCode::is_datatype_mismatch) {
                            DbConstraintKind::DatatypeMismatch
                        } else {
                            DbConstraintKind::from(kind)
                        };
                    let constraint_name: Option<String> =
                        db_err.constraint().map(ToOwned::to_owned);
                    Self::DbConstraint(DbConstraintError {
                        kind: constraint_kind,
                        sqlite_code,
                        constraint_name,
                        message: db_err.message().to_string(),
                    })
                } else {
                    let is_busy: bool = sqlite_code.is_some_and(SqliteErrorCode::is_busy);
                    Self::DbOperation(DbOperationError {
                        sqlite_code,
                        is_busy,
                        message: db_err.message().to_string(),
                    })
                }
            }
            sqlx::Error::Decode(inner) => Self::DbRead(DbReadError {
                kind: DbReadErrorKind::Decode,
                message: inner.to_string(),
            }),
            sqlx::Error::ColumnIndexOutOfBounds { index, len } => Self::DbRead(DbReadError {
                kind: DbReadErrorKind::ColumnIndexOutOfBounds,
                message: format!("column index {index} out of bounds (len={len})"),
            }),
            sqlx::Error::ColumnNotFound(col) => Self::DbRead(DbReadError {
                kind: DbReadErrorKind::ColumnNotFound,
                message: format!("column not found: {col}"),
            }),
            sqlx::Error::ColumnDecode { index, source } => Self::DbRead(DbReadError {
                kind: DbReadErrorKind::Decode,
                message: format!("failed to decode column {index}: {source}"),
            }),
            sqlx::Error::RowNotFound => Self::DbRead(DbReadError {
                kind: DbReadErrorKind::RowNotFound,
                message: "row not found".to_string(),
            }),
            other => Self::DbOperation(DbOperationError {
                sqlite_code: None,
                is_busy: false,
                message: other.to_string(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CoreError;
    use crate::error::{
        AuthorizationError, ConflictError, DaoConversionError, DataIntegrityError,
        DbConstraintError, DbConstraintKind, DbOperationError, DbReadError, DbReadErrorKind,
        DomainValidationError, ErrorCode, JournalError, JournalErrorKind, NotFoundError,
        TransactionError,
    };

    /// CoreError の各バリアントが一意に対応する ErrorCode へ分類されること
    #[test]
    fn maps_each_core_error_variant_to_distinct_error_code() {
        let cases: [(CoreError, ErrorCode); 11] = [
            (
                CoreError::Authorization(AuthorizationError::ownership_mismatch("honey_bottle")),
                ErrorCode::AuthorizationError,
            ),
            (
                CoreError::NotFound(NotFoundError::new("honey_bottle", "not found")),
                ErrorCode::NotFoundError,
            ),
            (
                CoreError::Conflict(ConflictError::new("IDEMPOTENCY_CONFLICT", "conflict")),
                ErrorCode::ConflictError,
            ),
            (
                CoreError::DomainValidation(DomainValidationError::new("f", "C", "m")),
                ErrorCode::DomainValidationError,
            ),
            (
                CoreError::DaoConversion(DaoConversionError::new("f", "i64", "m")),
                ErrorCode::DaoConversionError,
            ),
            (
                CoreError::DbConstraint(DbConstraintError {
                    kind: DbConstraintKind::Unique,
                    sqlite_code: None,
                    constraint_name: None,
                    message: "unique".to_string(),
                }),
                ErrorCode::DbConstraintError,
            ),
            (
                CoreError::DbOperation(DbOperationError {
                    sqlite_code: None,
                    is_busy: false,
                    message: "op".to_string(),
                }),
                ErrorCode::DbOperationError,
            ),
            (
                CoreError::DbRead(DbReadError {
                    kind: DbReadErrorKind::RowNotFound,
                    message: "read".to_string(),
                }),
                ErrorCode::DbReadError,
            ),
            (
                CoreError::DataIntegrity(DataIntegrityError::new("tbl", "col", "corrupt")),
                ErrorCode::DataIntegrityError,
            ),
            (
                CoreError::Journal(JournalError::new(
                    JournalErrorKind::WriteFailed,
                    None,
                    None,
                    "write",
                )),
                ErrorCode::JournalError,
            ),
            (
                CoreError::Transaction(TransactionError::BeginFailed {
                    sqlite_code: None,
                    message: "busy".to_string(),
                }),
                ErrorCode::TransactionError,
            ),
        ];

        for (err, expected) in cases {
            assert_eq!(err.error_code(), expected);
        }
    }

    /// sqlx の RowNotFound・ColumnNotFound・ColumnIndexOutOfBounds・Decode・ColumnDecode が原因種別付き DbReadError へ分類されること
    #[test]
    fn classifies_sqlx_decode_and_row_not_found_as_db_read() {
        let err: CoreError = CoreError::from_sqlx(sqlx::Error::RowNotFound);
        assert_eq!(err.error_code(), ErrorCode::DbReadError);
        match err {
            CoreError::DbRead(r) => assert_eq!(r.kind, DbReadErrorKind::RowNotFound),
            other => panic!("expected DbRead(RowNotFound), got {other:?}"),
        }

        let col_err: CoreError =
            CoreError::from_sqlx(sqlx::Error::ColumnNotFound("missing".to_string()));
        assert_eq!(col_err.error_code(), ErrorCode::DbReadError);
        match col_err {
            CoreError::DbRead(r) => assert_eq!(r.kind, DbReadErrorKind::ColumnNotFound),
            other => panic!("expected DbRead(ColumnNotFound), got {other:?}"),
        }

        let idx_err: CoreError =
            CoreError::from_sqlx(sqlx::Error::ColumnIndexOutOfBounds { index: 5, len: 2 });
        assert_eq!(idx_err.error_code(), ErrorCode::DbReadError);
        match idx_err {
            CoreError::DbRead(r) => assert_eq!(r.kind, DbReadErrorKind::ColumnIndexOutOfBounds),
            other => panic!("expected DbRead(ColumnIndexOutOfBounds), got {other:?}"),
        }

        let decode_err: CoreError = CoreError::from_sqlx(sqlx::Error::Decode(Box::new(
            std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid utf8 payload"),
        )));
        assert_eq!(decode_err.error_code(), ErrorCode::DbReadError);
        match decode_err {
            CoreError::DbRead(r) => assert_eq!(r.kind, DbReadErrorKind::Decode),
            other => panic!("expected DbRead(Decode), got {other:?}"),
        }

        let col_decode_err: CoreError = CoreError::from_sqlx(sqlx::Error::ColumnDecode {
            index: "0".to_string(),
            source: Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid column value",
            )),
        });
        assert_eq!(col_decode_err.error_code(), ErrorCode::DbReadError);
        match col_decode_err {
            CoreError::DbRead(r) => assert_eq!(r.kind, DbReadErrorKind::Decode),
            other => panic!("expected DbRead(Decode) for ColumnDecode, got {other:?}"),
        }
    }
}
