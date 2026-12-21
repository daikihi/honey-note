//! DTO 解析前リクエストログ記録ミドルウェア（`RequestLoggingMiddleware`）。
//!
//! 責務:
//! - リクエストごとに `http_request_id`（UUID v4）を発行して `HttpRequest::extensions()` に格納する。
//! - 認証・CSRF・DTO 解析より前に `request.received`（`method`, `path`, `remote_addr`）を記録する
//!   （クエリ文字列・ヘッダ・Cookie・ボディは一切記録しない）。
//! - レスポンス返却時に `V2RejectionRecord` が添付されている（または 4xx 応答の）場合、
//!   同一 `http_request_id` で `request.rejected` を 1 回だけ記録する。
//! - すべてのレスポンスへ `X-Request-Id` ヘッダを付与する。

use crate::v2::error::{V2ApiError, V2RejectionRecord};
use crate::v2::middleware::request_context::{HttpRequestContext, X_REQUEST_ID_HEADER};
use crate::v2::state::V2AppState;
use actix_web::dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform};
use actix_web::http::header::{HeaderName, HeaderValue};
use actix_web::http::StatusCode;
use actix_web::{web, Error, HttpMessage};
use futures_util::future::{ready, LocalBoxFuture, Ready};
use uuid::Uuid;
use v2_core::error::ErrorCode;
use v2_core::logging::{LogContext, LogEvent, RequestReceivedPayload, RequestRejectedPayload};

/// v2 スコープ向けの構造化リクエストログミドルウェアファクトリ。
#[derive(Debug, Clone, Copy, Default)]
pub struct RequestLoggingMiddleware;

impl<S, B> Transform<S, ServiceRequest> for RequestLoggingMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type InitError = ();
    type Transform = RequestLoggingService<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(RequestLoggingService { service }))
    }
}

/// `RequestLoggingMiddleware` の実体サービス。
pub struct RequestLoggingService<S> {
    service: S,
}

impl<S, B> Service<ServiceRequest> for RequestLoggingService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let http_request_id: String = Uuid::new_v4().to_string();
        req.extensions_mut().insert(HttpRequestContext {
            http_request_id: http_request_id.clone(),
        });

        let state: Option<web::Data<V2AppState>> = req.app_data::<web::Data<V2AppState>>().cloned();
        if state.is_none() {
            log::error!(
                "V2AppState is missing from request app_data; skipping v2 operation log: http_request_id={}",
                http_request_id
            );
        }

        // 認証・CSRF・DTO 解析より前に request.received を記録する（クエリ・ヘッダ・ボディ非出力）。
        if let Some(ref v2_state) = state {
            let received_payload: RequestReceivedPayload = RequestReceivedPayload {
                method: req.method().as_str().to_string(),
                path: req.path().to_string(),
                remote_addr: req.peer_addr().map(|addr| addr.ip().to_string()),
            };
            let context: LogContext = LogContext::empty().with_http_request_id(&http_request_id);
            v2_state.record_event(context, LogEvent::RequestReceived(received_payload));
        }

        let fut: S::Future = self.service.call(req);
        Box::pin(async move {
            match fut.await {
                Ok(mut response) => {
                    if let Some(ref v2_state) = state {
                        let rejection: Option<V2RejectionRecord> = response
                            .response()
                            .extensions()
                            .get::<V2RejectionRecord>()
                            .cloned();

                        if let Some(record) = rejection {
                            emit_rejection(v2_state, &http_request_id, record);
                        } else if let Some(fallback) =
                            fallback_rejection_for_status(response.status())
                        {
                            emit_rejection(v2_state, &http_request_id, fallback);
                        }
                    }

                    if let Ok(header_value) = HeaderValue::from_str(&http_request_id) {
                        response
                            .headers_mut()
                            .insert(HeaderName::from_static(X_REQUEST_ID_HEADER), header_value);
                    }
                    Ok(response)
                }
                Err(err) => {
                    if let Some(ref v2_state) = state {
                        let status: StatusCode = err.as_response_error().status_code();
                        let record: Option<V2RejectionRecord> =
                            if let Some(api_err) = err.as_error::<V2ApiError>() {
                                Some(api_err.to_rejection_record())
                            } else {
                                fallback_rejection_for_status(status)
                            };
                        if let Some(rec) = record {
                            emit_rejection(v2_state, &http_request_id, rec);
                        }
                    }
                    Err(err)
                }
            }
        })
    }
}

fn emit_rejection(state: &V2AppState, http_request_id: &str, record: V2RejectionRecord) {
    let mut context: LogContext = LogContext::empty().with_http_request_id(http_request_id);
    if let Some(user_id) = record.actor_user_id {
        context = context.with_actor_user_id(user_id);
    }
    let payload: RequestRejectedPayload = RequestRejectedPayload {
        error_code: record.error_code,
        field: record.field,
        validation_code: record.validation_code,
        reason: record.reason,
    };
    state.record_event(context, LogEvent::RequestRejected(payload));
}

fn fallback_rejection_for_status(status: StatusCode) -> Option<V2RejectionRecord> {
    if !status.is_client_error() {
        return None;
    }
    let (error_code, validation_code, reason): (ErrorCode, &str, &str) = match status {
        StatusCode::UNAUTHORIZED => (
            ErrorCode::AuthenticationError,
            "UNAUTHENTICATED",
            "Authentication required",
        ),
        StatusCode::FORBIDDEN => (
            ErrorCode::AuthorizationError,
            "FORBIDDEN",
            "Request forbidden",
        ),
        StatusCode::NOT_FOUND => (ErrorCode::DtoValidationError, "NOT_FOUND", "Not found"),
        StatusCode::METHOD_NOT_ALLOWED => (
            ErrorCode::DtoValidationError,
            "METHOD_NOT_ALLOWED",
            "Method not allowed",
        ),
        StatusCode::PAYLOAD_TOO_LARGE => (
            ErrorCode::DtoValidationError,
            "PAYLOAD_TOO_LARGE",
            "Request body exceeds maximum allowed size",
        ),
        StatusCode::UNSUPPORTED_MEDIA_TYPE => (
            ErrorCode::DtoValidationError,
            "UNSUPPORTED_MEDIA_TYPE",
            "Unsupported media type",
        ),
        _ => (
            ErrorCode::DtoValidationError,
            "CLIENT_ERROR",
            "Request rejected",
        ),
    };
    Some(V2RejectionRecord {
        error_code,
        field: None,
        validation_code: validation_code.to_string(),
        reason: reason.to_string(),
        actor_user_id: None,
    })
}
