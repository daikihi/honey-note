//! HoneyNote v2 スコープ向け厳格 CORS ビルダー。
//!
//! 責務:
//! - `Cors::permissive()` を一切使用せず、`V2SecurityConfig::is_origin_allowed` を満たす
//!   オリジン（同一オリジンまたは明示許可オリジン）に対してのみ CORS ヘッダを許可する。
//! - 許可外オリジンへは `Access-Control-Allow-Origin` を返さない。
//! - 状態変更メソッドの最終遮断は内側の `CsrfOriginMiddleware` が担うため、
//!   `block_on_origin_mismatch(false)` として `request.received` / `request.rejected` の記録を保証する。

use crate::v2::config::V2SecurityConfig;
use crate::v2::middleware::request_context::X_REQUEST_ID_HEADER;
use actix_cors::Cors;
use actix_web::dev::RequestHead;
use actix_web::http::header::{HeaderName, HeaderValue, CONTENT_TYPE};
use actix_web::http::Method;
use std::sync::Arc;

/// v2 スコープ用の厳格な `Cors` ミドルウェアを構築する。
pub fn build_v2_cors(security: Arc<V2SecurityConfig>) -> Cors {
    Cors::default()
        .allowed_origin_fn(move |origin: &HeaderValue, req_head: &RequestHead| {
            let Ok(raw_origin) = origin.to_str() else {
                return false;
            };
            security.is_origin_allowed(raw_origin, &req_head.headers)
        })
        .allowed_methods(vec![
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allowed_headers(vec![CONTENT_TYPE])
        .expose_headers(vec![HeaderName::from_static(X_REQUEST_ID_HEADER)])
        .supports_credentials()
        .block_on_origin_mismatch(false)
        .max_age(600)
}
