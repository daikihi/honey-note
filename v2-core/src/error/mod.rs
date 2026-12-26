//! HoneyNote v2 共通エラーモジュールの公開エントリポイント。
//!
//! 責務:
//! - 細粒度エラーファイル群のモジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod authorization_error;
pub mod conflict_error;
pub mod core_error;
pub mod dao_conversion;
pub mod data_integrity;
pub mod db_error;
pub mod domain_validation;
pub mod error_code;
pub mod journal_error;
pub mod not_found_error;
pub mod transaction_error;
pub mod transaction_outcome;

pub use authorization_error::AuthorizationError;
pub use conflict_error::ConflictError;
pub use core_error::CoreError;
pub use dao_conversion::DaoConversionError;
pub use data_integrity::DataIntegrityError;
pub use db_error::{
    extract_sqlite_code, DbConstraintError, DbConstraintKind, DbOperationError, DbReadError,
    DbReadErrorKind, SqliteErrorCode,
};
pub use domain_validation::DomainValidationError;
pub use error_code::ErrorCode;
pub use journal_error::{JournalError, JournalErrorKind};
pub use not_found_error::NotFoundError;
pub use transaction_error::{TransactionError, TransactionStage};
pub use transaction_outcome::TransactionOutcome;
