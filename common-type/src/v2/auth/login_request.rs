//! `POST /honey-note/api/v2/auth/login` リクエスト DTO。
//!
//! 不変条件:
//! - `#[serde(deny_unknown_fields)]` により未定義フィールドを拒否する。
//! - `Debug` 出力では `password` を `"[REDACTED]"` としてマスクする。

use serde::{Deserialize, Serialize};
use std::fmt;

/// v2 ログインリクエスト。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2LoginRequest {
    /// ログインユーザー名（サーバー側で Trim + 小文字正規化を行う）。
    pub username: String,
    /// パスワード（平文で受信し、bcrypt 照合後に即座に破棄する。ログ非出力）。
    pub password: String,
}

impl fmt::Debug for V2LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("V2LoginRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::V2LoginRequest;

    /// 未知フィールドを拒否し、Debug 出力にパスワードが含まれないこと
    #[test]
    fn rejects_unknown_fields_and_redacts_password_in_debug() {
        let raw_unknown: &str = r#"{"username":"alice","password":"secret","extra":true}"#;
        assert!(serde_json::from_str::<V2LoginRequest>(raw_unknown).is_err());

        let req: V2LoginRequest = serde_json::from_str(r#"{"username":"alice","password":"secret"}"#)
            .expect("valid login request");
        let debug_text: String = format!("{req:?}");
        assert!(!debug_text.contains("secret"));
        assert!(debug_text.contains("[REDACTED]"));
    }
}
