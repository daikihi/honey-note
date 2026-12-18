//! HoneyNote v2 ルーティングおよびミドルウェア構成（`/honey-note/api/v2`）。
//!
//! ミドルウェア実行順序（Actix-web は後に `.wrap()` したものが外側で先に実行される）:
//! 1. 外側: `build_v2_cors`（許可外オリジンへ `Access-Control-Allow-Origin` を返さない）
//! 2. 中間: `RequestLoggingMiddleware`（`http_request_id` 発行・`request.received` / `request.rejected`・`X-Request-Id`）
//! 3. 内側: `CsrfOriginMiddleware`（状態変更メソッドの `Origin` 必須・一致検証）
//! 4. ハンドラ抽出子: `AuthenticatedV2User` / `StrictJson<T>`

use crate::v2::config::V2SecurityConfig;
use crate::v2::controllers::auth;
use crate::v2::middleware::{build_v2_cors, CsrfOriginMiddleware, RequestLoggingMiddleware};
use crate::v2::state::V2AppState;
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
    let scope = web::scope(V2_API_PREFIX)
        .app_data(web::Data::new(state))
        .wrap(CsrfOriginMiddleware)
        .wrap(RequestLoggingMiddleware)
        .wrap(build_v2_cors(security))
        .service(auth::login)
        .service(auth::logout)
        .service(auth::me)
        .configure(extra);

    cfg.service(scope);
}
