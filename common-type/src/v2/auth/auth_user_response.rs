//! 認証済みユーザー情報レスポンス DTO（`login` / `me` 共通）。
//!
//! 責務:
//! - パスワードハッシュやメールアドレスハッシュ等の機密項目を型レベルで含めない。

use serde::{Deserialize, Serialize};

/// v2 認証済みユーザー情報レスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2AuthUserResponse {
    /// ユーザー内部 ID（`i64 >= 1`）。
    pub user_id: i64,
    /// 正規化済みユーザー名。
    pub username: String,
    /// 表示名（未設定時は `None`）。
    pub display_name: Option<String>,
}
