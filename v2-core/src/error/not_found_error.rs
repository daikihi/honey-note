//! リソース不在エラー（`NotFoundError`）。
//!
//! 責務:
//! - 指定された ID に対応するエンティティが DB に存在しないことを表現する。
//! - DB 読込障害（`DbReadError`）とは明確に区別し、HTTP 層では `404 Not Found` へ対応付ける。

use thiserror::Error;

/// 指定されたリソースが存在しない場合のエラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("not found ({resource}): {message}")]
pub struct NotFoundError {
    /// 対象リソース名（例: `"honey_product"`, `"honey_product_variant"`, `"honey_bottle"`）。
    pub resource: String,
    /// 機密情報を含まない安全な説明メッセージ。
    pub message: String,
}

impl NotFoundError {
    /// `NotFoundError` を生成する。
    pub fn new(resource: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            resource: resource.into(),
            message: message.into(),
        }
    }
}
