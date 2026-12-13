//! 永続化データの整合性違反エラー（`DataIntegrityError`）。
//!
//! 不変条件（Invariant）:
//! - DB や Journal から不正値・非正規化値を読み込んだ場合、勝手に Trim / 正規化 / 修復して
//!   ドメイン型へ変換してはならず、必ず `DataIntegrityError` として検出する。

use thiserror::Error;

/// 保存済みデータベースや Journal の値が期待する不変条件に違反している場合のエラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("data integrity error at '{source_location}' field '{field}': {message}")]
pub struct DataIntegrityError {
    /// 破損を検出したテーブル名・パーサ・ローダ等の位置情報。
    pub source_location: String,
    /// 不変条件に違反したカラム名またはフィールド名。
    pub field: String,
    /// 違反内容の説明（秘密情報を含めないこと）。
    pub message: String,
}

impl DataIntegrityError {
    /// 新しい `DataIntegrityError` を生成する。
    pub fn new(
        source_location: impl Into<String>,
        field: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            source_location: source_location.into(),
            field: field.into(),
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DataIntegrityError;

    /// DataIntegrityError が検出箇所とフィールド情報を保持して整形されること
    #[test]
    fn formats_data_integrity_error_cleanly() {
        let err: DataIntegrityError = DataIntegrityError::new(
            "honey_bottles.created_at",
            "created_at",
            "offset must be +09:00",
        );
        assert_eq!(err.source_location, "honey_bottles.created_at");
        assert_eq!(err.field, "created_at");
        assert!(err.to_string().contains("+09:00"));
    }
}
