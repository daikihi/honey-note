//! HoneyNote v2 セッション保存データ（`V2SessionData`）。
//!
//! 責務:
//! - v1 セッションキー（`"user"`, `user_id: i32`）と衝突しないよう、
//!   専用キー `"v2_user"` に `user_id: i64` とスキーマバージョンを保存する。

use serde::{Deserialize, Serialize};

/// Cookie セッション内の v2 ユーザー情報キー。
pub const V2_SESSION_KEY: &str = "v2_user";

/// 現行の v2 セッションデータバージョン。
pub const V2_SESSION_VERSION: u32 = 1;

/// Cookie セッションに保存する v2 ユーザー識別データ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2SessionData {
    /// セッションデータ形式のバージョン。
    pub version: u32,
    /// `users.id` に対応する内部 ID（`i64 >= 1`）。
    pub user_id: i64,
    /// 正規化済みログインユーザー名。
    pub username: String,
}

impl V2SessionData {
    /// 現行バージョンの `V2SessionData` を生成する。
    pub fn new(user_id: i64, username: String) -> Self {
        Self {
            version: V2_SESSION_VERSION,
            user_id,
            username,
        }
    }
}
