//! ドメイン不変条件違反エラー（`DomainValidationError`）。
//!
//! 責務:
//! - Value Object 生成や Entity 状態遷移時のドメイン不変条件違反を表現する。
//! - DB に既に格納されている破損レコードの読込失敗（`DataIntegrityError`）とは明確に区別する。

use thiserror::Error;

/// 入力値または業務操作がドメイン不変条件に違反した場合のエラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("domain validation error on '{field}' ({code}): {message}")]
pub struct DomainValidationError {
    /// 違反が発生した論理フィールド名または属性名。
    pub field: String,
    /// 安定ルール識別コード（例: `EMPTY_STRING`, `OUT_OF_RANGE`, `ARCHIVED_IMMUTABLE`）。
    pub code: String,
    /// 詳細説明メッセージ。
    pub message: String,
}

impl DomainValidationError {
    /// 新しい `DomainValidationError` を生成する。
    pub fn new(
        field: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            code: code.into(),
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DomainValidationError;

    /// DomainValidationError がフィールド名とルールコードを保持して整形されること
    #[test]
    fn formats_domain_validation_error_with_field_and_code() {
        let err: DomainValidationError =
            DomainValidationError::new("harvest_year", "OUT_OF_RANGE", "must be 1..=9999");
        assert_eq!(err.field, "harvest_year");
        assert_eq!(err.code, "OUT_OF_RANGE");
        assert!(err.to_string().contains("harvest_year"));
        assert!(err.to_string().contains("OUT_OF_RANGE"));
    }
}
