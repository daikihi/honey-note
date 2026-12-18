//! 厳格 JSON リクエスト抽出子（`StrictJson<T>`）。
//!
//! 責務:
//! - `Content-Type` が `application/json` であることを検証する（不一致は `415`）。
//! - `Content-Length` およびストリーミング受信バイト数が上限（既定 16 KiB）以内であることを
//!   検証し、超過時は即座に読み込みを打ち切って `413 Payload Too Large` を返す。
//! - `serde_json::from_slice` でデシリアライズし、失敗時は `serde_json::Error` の生文字列を
//!   **一切露出せず**（機密値断片のログ流出防止）、安全な固定コード・メッセージのみを返す。

use crate::v2::config::DEFAULT_V2_MAX_BODY_BYTES;
use crate::v2::error::V2ApiError;
use crate::v2::middleware::request_context::HttpRequestContext;
use crate::v2::state::V2AppState;
use actix_web::dev::Payload;
use actix_web::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use actix_web::{web, Error, FromRequest, HttpRequest};
use bytes::BytesMut;
use futures_util::future::LocalBoxFuture;
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::ops::Deref;

/// `Content-Type`・ボディ上限・安全なエラー分類を強制する JSON 抽出子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrictJson<T>(pub T);

impl<T> StrictJson<T> {
    /// 内部のデシリアライズ済み値を取り出す。
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> Deref for StrictJson<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

fn is_application_json(req: &HttpRequest) -> bool {
    let Some(raw) = req
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let essence: &str = raw.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case("application/json")
}

/// `serde_json::Error` から生入力値を含まない安全な `(validation_code, message)` を分類する。
fn classify_json_error(err: &serde_json::Error) -> (&'static str, &'static str) {
    if err.is_syntax() || err.is_eof() {
        return ("INVALID_JSON", "Invalid JSON syntax");
    }
    if err.is_data() {
        // 注意: serde_json 1.x のエラーメッセージ文言は semver 保証外だが、
        // 生入力値を露出せずに分類するため固定プレフィックス照合を用い、統合テストで挙動を担保する。
        let raw_msg: String = err.to_string();
        if raw_msg.contains("unknown field `") {
            return ("UNKNOWN_FIELD", "Unknown field in request body");
        }
        if raw_msg.contains("missing field `") {
            return ("MISSING_FIELD", "Missing required field");
        }
        return ("INVALID_FIELD_VALUE", "Invalid request body format");
    }
    ("INVALID_JSON", "Failed to parse request body")
}

impl<T> FromRequest for StrictJson<T>
where
    T: DeserializeOwned + 'static,
{
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, payload: &mut Payload) -> Self::Future {
        let http_request_id: String = HttpRequestContext::id_from_request(req);
        let max_body_bytes: usize = req
            .app_data::<web::Data<V2AppState>>()
            .map(|state| state.security().max_body_bytes())
            .unwrap_or(DEFAULT_V2_MAX_BODY_BYTES);

        if !is_application_json(req) {
            let err: V2ApiError = V2ApiError::unsupported_media_type(http_request_id);
            return Box::pin(async move { Err(err.into()) });
        }

        if let Some(len_header) = req.headers().get(CONTENT_LENGTH) {
            let parsed_len: Option<usize> = len_header
                .to_str()
                .ok()
                .and_then(|s: &str| s.trim().parse::<usize>().ok());
            match parsed_len {
                Some(len) if len > max_body_bytes => {
                    let err: V2ApiError = V2ApiError::payload_too_large(http_request_id);
                    return Box::pin(async move { Err(err.into()) });
                }
                None => {
                    let err: V2ApiError = V2ApiError::bad_request(
                        "INVALID_CONTENT_LENGTH",
                        "Invalid Content-Length header",
                        http_request_id,
                    );
                    return Box::pin(async move { Err(err.into()) });
                }
                Some(_) => {}
            }
        }

        let mut stream: Payload = payload.take();
        Box::pin(async move {
            let mut body: BytesMut = BytesMut::new();
            while let Some(chunk_result) = stream.next().await {
                let Ok(chunk) = chunk_result else {
                    return Err(V2ApiError::bad_request(
                        "INVALID_BODY_STREAM",
                        "Failed to read request body",
                        http_request_id,
                    )
                    .into());
                };
                if body.len().saturating_add(chunk.len()) > max_body_bytes {
                    return Err(V2ApiError::payload_too_large(http_request_id).into());
                }
                body.extend_from_slice(&chunk);
            }

            let parsed: T = serde_json::from_slice::<T>(&body).map_err(|err| {
                let (code, message): (&'static str, &'static str) = classify_json_error(&err);
                V2ApiError::bad_request(code, message, http_request_id)
            })?;
            Ok(Self(parsed))
        })
    }
}
