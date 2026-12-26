//! 認可・所有権違反エラー（`AuthorizationError`）。
//!
//! 責務:
//! - 認証済みユーザーが他ユーザー所有リソースへアクセスしようとした場合などの認可違反を表す。
//! - 運用ログ（`operation.failed`）では `AUTHORIZATION_ERROR` / `OWNERSHIP_MISMATCH` として監査記録しつつ、
//!   HTTP 層では存在推測防止のため `404 Not Found` へ変換できる構造を提供する。

use thiserror::Error;

/// リソース所有権不一致などの認可エラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("authorization error ({code}): {message}")]
pub struct AuthorizationError {
    /// 機械判別可能な認可エラーコード（例: `"OWNERSHIP_MISMATCH"`）。
    pub code: String,
    /// サーバー側監査用の安全な説明メッセージ。
    pub message: String,
}

impl AuthorizationError {
    /// `AuthorizationError` を生成する。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// 所有権不一致（`OWNERSHIP_MISMATCH`）エラーを生成する。
    pub fn ownership_mismatch(resource: &str) -> Self {
        Self::new(
            "OWNERSHIP_MISMATCH",
            format!("actor does not own the requested {resource}"),
        )
    }
}
