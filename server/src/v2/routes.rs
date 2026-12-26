//! HoneyNote v2 ルーティングおよびミドルウェア構成（`/honey-note/api/v2`）。
//!
//! ミドルウェア実行順序（Actix-web は後に `.wrap()` したものが外側で先に実行される）:
//! 1. 最外側: `RequestLoggingMiddleware`（preflight を含む全応答で `http_request_id` 発行・
//!    `request.received` / `request.rejected` 記録・`X-Request-Id` 付与）
//! 2. CORS: `build_v2_cors`（許可外オリジンへ `Access-Control-Allow-Origin` を返さない）
//! 3. セッション: `build_v2_session_middleware`（v2 専用 Cookie `honey_note_v2_session`・
//!    `Path=/honey-note/api/v2` で v1 セッションと物理分離）
//! 4. 内側: `CsrfOriginMiddleware`（状態変更メソッドの `Origin` 必須・一致検証）
//! 5. ハンドラ抽出子: `AuthenticatedV2User` / `StrictJson<T>`

use crate::v2::config::V2SecurityConfig;
use crate::v2::controllers::{auth, bottles, products};
use crate::v2::error::V2ApiError;
use crate::v2::middleware::{
    build_v2_cors, build_v2_session_middleware, CsrfOriginMiddleware, HttpRequestContext,
    RequestLoggingMiddleware,
};
use crate::v2::state::V2AppState;
use actix_web::cookie::Key;
use actix_web::web;
use std::sync::Arc;

/// HoneyNote v2 API のベースパスプレフィックス。
pub const V2_API_PREFIX: &str = "/honey-note/api/v2";

/// `/honey-note/api/v2` スコープを `ServiceConfig` へ登録する。
pub fn configure_v2_routes(cfg: &mut web::ServiceConfig, state: V2AppState) {
    configure_v2_routes_with_extra(cfg, state, |_extra: &mut web::ServiceConfig| {});
}

/// 統合テスト等で追加ルートを同一ミドルウェア・同一スコープ配下に登録するためのヘルパー。
pub fn configure_v2_routes_with_extra<F>(
    cfg: &mut web::ServiceConfig,
    state: V2AppState,
    extra: F,
) where
    F: FnOnce(&mut web::ServiceConfig),
{
    let security: Arc<V2SecurityConfig> = Arc::clone(state.security());
    let session_key: Key = state.session_key().clone();
    let cookie_secure: bool = state.cookie_secure();
    let scope = web::scope(V2_API_PREFIX)
        .app_data(web::Data::new(state))
        .app_data(web::PathConfig::default().error_handler(|_err, req| {
            // 非整数・i64 範囲外などのパスパラメータ抽出失敗も 400 Bad Request へ統一し、生パス値は露出しない。
            V2ApiError::bad_request(
                "PATH_PARAMETER_INVALID",
                "Path parameter is invalid",
                HttpRequestContext::id_from_request(req),
            )
            .into()
        }))
        .wrap(CsrfOriginMiddleware)
        .wrap(build_v2_session_middleware(session_key, cookie_secure))
        .wrap(build_v2_cors(security))
        .wrap(RequestLoggingMiddleware)
        .service(auth::login)
        .service(auth::logout)
        .service(auth::me)
        .service(products::create_product)
        .service(products::list_products)
        .service(products::get_product)
        .service(products::create_variant)
        .service(products::list_variants)
        .service(bottles::create_bottles)
        .service(bottles::list_bottles)
        .service(bottles::get_bottle)
        .service(bottles::update_management_number)
        .service(bottles::archive_bottle)
        .service(bottles::restore_bottle)
        .configure(extra);

    cfg.service(scope);
}
