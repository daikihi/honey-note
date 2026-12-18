//! リクエスト単位の追跡コンテキスト（`HttpRequestContext`）。
//!
//! 責務:
//! - HTTP 試行ごとに発行された `http_request_id`（UUID v4）を `HttpRequest::extensions()` に保持し、
//!   ミドルウェア・抽出子・ハンドラ・エラーレスポンス・`X-Request-Id` ヘッダ間で共有する。

use actix_web::dev::ServiceRequest;
use actix_web::{HttpMessage, HttpRequest};

/// レスポンスへ付与するリクエスト追跡 ID ヘッダ名。
pub const X_REQUEST_ID_HEADER: &str = "x-request-id";

/// HTTP 試行 1 件に紐づく追跡情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequestContext {
    /// HTTP 試行ごとに新規発行される UUID v4 文字列。
    pub http_request_id: String,
}

impl HttpRequestContext {
    /// `HttpRequest` の拡張領域から `http_request_id` を取得する。
    ///
    /// ミドルウェア外で呼び出された場合でも空文字を避けるため、未設定時は `"unknown"` を返す。
    pub fn id_from_request(req: &HttpRequest) -> String {
        req.extensions()
            .get::<HttpRequestContext>()
            .map(|ctx: &HttpRequestContext| ctx.http_request_id.clone())
            .unwrap_or_else(|| "unknown".to_string())
    }

    /// `ServiceRequest` の拡張領域から `http_request_id` を取得する。
    pub fn id_from_service_request(req: &ServiceRequest) -> String {
        req.extensions()
            .get::<HttpRequestContext>()
            .map(|ctx: &HttpRequestContext| ctx.http_request_id.clone())
            .unwrap_or_else(|| "unknown".to_string())
    }
}
