//! v1 / v2 それぞれに独立したセッションミドルウェア構築ヘルパー。
//!
//! 責務:
//! - v1 用（`honey_note_session`）と v2 用（`honey_note_v2_session`、`Path=/honey-note/api/v2`）の
//!   Cookie を物理分離し、v2 の認証拒否やログアウト時の `session.purge()` が v1 の有効セッションへ
//!   影響しないことを保証する。
//! - 双方とも `HttpOnly(true)`、`SameSite::Lax`、および本番時の `Secure(true)` を明示設定する。

use crate::v2::routes::V2_API_PREFIX;
use actix_session::storage::CookieSessionStore;
use actix_session::SessionMiddleware;
use actix_web::cookie::{Key, SameSite};

/// v1 用のセッション Cookie 名（既存互換）。
pub const V1_SESSION_COOKIE_NAME: &str = "honey_note_session";

/// v2 専用のセッション Cookie 名（v1 と物理分離）。
pub const V2_SESSION_COOKIE_NAME: &str = "honey_note_v2_session";

/// v1 スコープ向けの `SessionMiddleware` を構築する。
pub fn build_v1_session_middleware(
    secret_key: Key,
    is_production: bool,
) -> SessionMiddleware<CookieSessionStore> {
    SessionMiddleware::builder(CookieSessionStore::default(), secret_key)
        .cookie_name(V1_SESSION_COOKIE_NAME.to_string())
        .cookie_http_only(true)
        .cookie_same_site(SameSite::Lax)
        .cookie_secure(is_production)
        .build()
}

/// v2 スコープ専用の `SessionMiddleware` を構築する（`Path=/honey-note/api/v2`）。
pub fn build_v2_session_middleware(
    secret_key: Key,
    is_production: bool,
) -> SessionMiddleware<CookieSessionStore> {
    SessionMiddleware::builder(CookieSessionStore::default(), secret_key)
        .cookie_name(V2_SESSION_COOKIE_NAME.to_string())
        .cookie_path(V2_API_PREFIX.to_string())
        .cookie_http_only(true)
        .cookie_same_site(SameSite::Lax)
        .cookie_secure(is_production)
        .build()
}
