//! `POST /honey-note/api/v2/auth/logout` レスポンス DTO。

use serde::{Deserialize, Serialize};

/// v2 ログアウトレスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2LogoutResponse {
    /// セッション破棄が完了した場合に `true`。
    pub logged_out: bool,
}
