//! HoneyNote v2 全体で共有する安定エラーコード定義（Stable Error Code）。
//!
//! 不変条件（Invariants）:
//! - 各バリアントは HTTP エラー応答・構造化ログ・診断レポートで一貫して利用される
//!   固定の SCREAMING_SNAKE_CASE 文字列と 1 対 1 で対応する。

use serde::{Deserialize, Serialize};
use std::fmt;

/// DTO・ドメイン・DAO・DB・整合性・Journal・Transaction 制御の失敗を区別する安定エラーコード。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorCode {
    #[serde(rename = "DTO_VALIDATION_ERROR")]
    DtoValidationError,
    #[serde(rename = "AUTHENTICATION_ERROR")]
    AuthenticationError,
    #[serde(rename = "AUTHORIZATION_ERROR")]
    AuthorizationError,
    #[serde(rename = "NOT_FOUND_ERROR")]
    NotFoundError,
    #[serde(rename = "CONFLICT_ERROR")]
    ConflictError,
    #[serde(rename = "DOMAIN_VALIDATION_ERROR")]
    DomainValidationError,
    #[serde(rename = "DAO_CONVERSION_ERROR")]
    DaoConversionError,
    #[serde(rename = "DB_CONSTRAINT_ERROR")]
    DbConstraintError,
    #[serde(rename = "DB_OPERATION_ERROR")]
    DbOperationError,
    #[serde(rename = "DB_READ_ERROR")]
    DbReadError,
    #[serde(rename = "DATA_INTEGRITY_ERROR")]
    DataIntegrityError,
    #[serde(rename = "JOURNAL_ERROR")]
    JournalError,
    #[serde(rename = "TRANSACTION_ERROR")]
    TransactionError,
}

impl ErrorCode {
    /// エラーコードの安定文字列表現を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DtoValidationError => "DTO_VALIDATION_ERROR",
            Self::AuthenticationError => "AUTHENTICATION_ERROR",
            Self::AuthorizationError => "AUTHORIZATION_ERROR",
            Self::NotFoundError => "NOT_FOUND_ERROR",
            Self::ConflictError => "CONFLICT_ERROR",
            Self::DomainValidationError => "DOMAIN_VALIDATION_ERROR",
            Self::DaoConversionError => "DAO_CONVERSION_ERROR",
            Self::DbConstraintError => "DB_CONSTRAINT_ERROR",
            Self::DbOperationError => "DB_OPERATION_ERROR",
            Self::DbReadError => "DB_READ_ERROR",
            Self::DataIntegrityError => "DATA_INTEGRITY_ERROR",
            Self::JournalError => "JOURNAL_ERROR",
            Self::TransactionError => "TRANSACTION_ERROR",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::ErrorCode;
    use std::collections::HashSet;

    /// 全 ErrorCode バリアントが重複のない安定文字列コードと JSON 表現を持つこと
    #[test]
    fn all_error_codes_have_unique_stable_strings() {
        let all: [ErrorCode; 13] = [
            ErrorCode::DtoValidationError,
            ErrorCode::AuthenticationError,
            ErrorCode::AuthorizationError,
            ErrorCode::NotFoundError,
            ErrorCode::ConflictError,
            ErrorCode::DomainValidationError,
            ErrorCode::DaoConversionError,
            ErrorCode::DbConstraintError,
            ErrorCode::DbOperationError,
            ErrorCode::DbReadError,
            ErrorCode::DataIntegrityError,
            ErrorCode::JournalError,
            ErrorCode::TransactionError,
        ];

        let mut seen: HashSet<&'static str> = HashSet::new();
        for code in all {
            assert!(
                seen.insert(code.as_str()),
                "duplicate code: {}",
                code.as_str()
            );
            let json: String = serde_json::to_string(&code).expect("serialize ErrorCode");
            assert_eq!(json, format!("\"{}\"", code.as_str()));
            let parsed: ErrorCode = serde_json::from_str(&json).expect("deserialize ErrorCode");
            assert_eq!(parsed, code);
        }
    }
}
