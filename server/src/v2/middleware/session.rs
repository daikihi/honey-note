//! v1 / v2 共通のセッションミドルウェア構築ヘルパー。
//!
//! 責務:
//! - Cookie 名 `honey_note_session`、`HttpOnly(true)`、`SameSite::Lax`、
//!   および本番時の `Secure(true)` を明示設定し、`main.rs` と統合テストで完全同一の属性を共有する。

use actix_session::storage::CookieSessionStore;
use actix_session::SessionMiddleware;
use actix_web::cookie::{Key, SameSite};

/// セッション Cookie 名。
pub const SESSION_COOKIE_NAME: &str = "honey_note_session";

/// `HttpOnly(true)` / `SameSite::Lax` を明示設定した `SessionMiddleware` を構築する。
pub fn build_session_middleware(
    secret_key: Key,
    is_production: bool,
) -> SessionMiddleware<CookieSessionStore> {
    SessionMiddleware::builder(CookieSessionStore::default(), secret_key)
        .cookie_name(SESSION_COOKIE_NAME.to_string())
        .cookie_http_only(true)
        .cookie_same_site(SameSite::Lax)
        .cookie_secure(is_production)
        .build()
}
