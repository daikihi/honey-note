//! 状態変更メソッド向け Origin / CSRF 検証ミドルウェア（`CsrfOriginMiddleware`）。
//!
//! 責務:
//! - `POST`, `PUT`, `PATCH`, `DELETE` リクエストに対して `Origin` ヘッダを必須とする。
//! - `V2SecurityConfig::is_origin_allowed`（`PublicScheme + Host` 同一オリジンまたは
//!   明示的な `allowed_origins`、`X-Forwarded-Proto` 等の偽装ヘッダは無視）で検証する。
//! - 欠落または不一致の場合は `403 Forbidden`（`AUTHORIZATION_ERROR`）の `ServiceResponse` を返し、
//!   外側の `RequestLoggingMiddleware` が確実に `request.rejected` と `X-Request-Id` を処理できるようにする。

use crate::v2::error::V2ApiError;
use crate::v2::middleware::request_context::HttpRequestContext;
use crate::v2::state::V2AppState;
use actix_web::body::EitherBody;
use actix_web::dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform};
use actix_web::http::header::ORIGIN;
use actix_web::http::Method;
use actix_web::{web, Error, ResponseError};
use futures_util::future::{ready, LocalBoxFuture, Ready};

/// 状態変更 HTTP メソッドに対する Origin 検証ミドルウェアファクトリ。
#[derive(Debug, Clone, Copy, Default)]
pub struct CsrfOriginMiddleware;

impl<S, B> Transform<S, ServiceRequest> for CsrfOriginMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<EitherBody<B>>;
    type Error = Error;
    type InitError = ();
    type Transform = CsrfOriginService<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(CsrfOriginService { service }))
    }
}

/// `CsrfOriginMiddleware` の実体サービス。
pub struct CsrfOriginService<S> {
    service: S,
}

fn is_state_changing_method(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

impl<S, B> Service<ServiceRequest> for CsrfOriginService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<EitherBody<B>>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        if is_state_changing_method(req.method()) {
            let http_request_id: String = HttpRequestContext::id_from_service_request(&req);
            let Some(state) = req.app_data::<web::Data<V2AppState>>().cloned() else {
                let err: V2ApiError = V2ApiError::forbidden(
                    "SECURITY_CONFIG_MISSING",
                    "Origin could not be verified",
                    http_request_id,
                );
                let response: ServiceResponse<EitherBody<B>> =
                    req.into_response(err.error_response().map_into_right_body());
                return Box::pin(async move { Ok(response) });
            };

            let rejection: Option<V2ApiError> = match req.headers().get(ORIGIN) {
                None => Some(V2ApiError::forbidden(
                    "ORIGIN_MISSING",
                    "Origin header is required",
                    http_request_id,
                )),
                Some(header_value) => match header_value.to_str() {
                    Err(_) => Some(V2ApiError::forbidden(
                        "ORIGIN_INVALID",
                        "Origin header is invalid",
                        http_request_id,
                    )),
                    Ok(origin)
                        if !state.security().is_origin_allowed(origin, req.headers()) =>
                    {
                        Some(V2ApiError::forbidden(
                            "ORIGIN_MISMATCH",
                            "Origin is not allowed",
                            http_request_id,
                        ))
                    }
                    Ok(_) => None,
                },
            };

            if let Some(err) = rejection {
                let response: ServiceResponse<EitherBody<B>> =
                    req.into_response(err.error_response().map_into_right_body());
                return Box::pin(async move { Ok(response) });
            }
        }

        let fut: S::Future = self.service.call(req);
        Box::pin(async move {
            let response: ServiceResponse<B> = fut.await?;
            Ok(response.map_into_left_body())
        })
    }
}
