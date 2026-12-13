//! DAO 層の型表現変換エラー（`DaoConversionError`）。
//!
//! 責務:
//! - ドメイン型と SQLite 格納型の間の表現差異・整数オーバーフロー（例: `u64 -> i64`）を
//!   明示エラーとして捕捉する。

use thiserror::Error;

/// ドメイン値を DB カラム型へ変換できない場合（オーバーフロー等）のエラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("dao conversion error on '{field}' to {target_type}: {message}")]
pub struct DaoConversionError {
    /// 変換対象のカラム名またはフィールド名。
    pub field: String,
    /// 変換先ストレージ型名（例: `i64`, `u64`, `TEXT`）。
    pub target_type: String,
    /// 変換失敗の理由（例: 範囲超過）。
    pub message: String,
}

impl DaoConversionError {
    /// 新しい `DaoConversionError` を生成する。
    pub fn new(
        field: impl Into<String>,
        target_type: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            target_type: target_type.into(),
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DaoConversionError;

    /// DaoConversionError が整数オーバーフロー時のフィールド・変換先型情報を保持すること
    #[test]
    fn captures_integer_overflow_metadata() {
        let err: DaoConversionError =
            DaoConversionError::new("serial_number", "i64", "value exceeds i64::MAX");
        assert_eq!(err.field, "serial_number");
        assert_eq!(err.target_type, "i64");
        assert!(err.to_string().contains("i64::MAX"));
    }
}
