//! HoneyNote v2 HTTP エラー表現（`V2ApiError`）と拒否ログ連携レコード（`V2RejectionRecord`）。
//!
//! 責務:
//! - 認証・認可・DTO 検証・DB 整合性エラーを統一された `V2ErrorResponse` JSON へ変換する。
//! - レスポンスの extensions へ `V2RejectionRecord` を添付し、`RequestLoggingMiddleware` が
//!   重複なく 1 回だけ `request.rejected` を記録できるようにする。
//! - `message` および `reason` には生のリクエストボディ値・`serde_json::Error` 生文字列・
//!   ヘッダ値・Cookie・パスワード・ハッシュ等の機密情報を一切含めない。

use actix_web::http::StatusCode;
use actix_web::{HttpResponse, ResponseError};
use common_type::v2::common::V2ErrorResponse;
use std::fmt;
use v2_core::domain::id::UserId;
use v2_core::error::ErrorCode;

/// `RequestLoggingMiddleware` へ拒否詳細を受け渡すためのレスポンス拡張データ。
#[derive(Debug, Clone)]
pub struct V2RejectionRecord {
    /// 共通エラー大分類。
    pub error_code: ErrorCode,
    /// 拒否対象フィールド名（リクエスト全体エラーの場合は `None`）。
    pub field: Option<String>,
    /// 機械判別可能なバリデーション／拒否コード。
    pub validation_code: String,
    /// 機密情報を含まない固定・安全な拒否理由。
    pub reason: String,
    /// 認証後に拒否された場合のユーザー ID（未認証時は `None`）。
    pub actor_user_id: Option<UserId>,
}

/// HoneyNote v2 HTTP エンドポイント共通エラー型。
#[derive(Debug, Clone)]
pub struct V2ApiError {
    status: StatusCode,
    error_code: ErrorCode,
    validation_code: String,
    message: String,
    field: Option<String>,
    http_request_id: String,
    actor_user_id: Option<UserId>,
}

impl V2ApiError {
    /// 安全な固定メッセージから `V2ApiError` を生成する。
    pub fn new(
        status: StatusCode,
        error_code: ErrorCode,
        validation_code: impl Into<String>,
        message: impl Into<String>,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self {
            status,
            error_code,
            validation_code: validation_code.into(),
            message: message.into(),
            field: None,
            http_request_id: http_request_id.into(),
            actor_user_id: None,
        }
    }

    /// 対象フィールド名を付与する。
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// 認証済みユーザー ID を付与する。
    pub fn with_actor_user_id(mut self, user_id: UserId) -> Self {
        self.actor_user_id = Some(user_id);
        self
    }

    /// `RequestLoggingMiddleware` 向けの `V2RejectionRecord` を構築する。
    pub fn to_rejection_record(&self) -> V2RejectionRecord {
        V2RejectionRecord {
            error_code: self.error_code,
            field: self.field.clone(),
            validation_code: self.validation_code.clone(),
            reason: self.message.clone(),
            actor_user_id: self.actor_user_id,
        }
    }

    /// `401 Unauthorized`（認証エラー）を生成する。
    pub fn unauthorized(
        validation_code: &'static str,
        message: &'static str,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            ErrorCode::AuthenticationError,
            validation_code,
            message,
            http_request_id,
        )
    }

    /// `403 Forbidden`（認可・Origin/CSRF・所有権エラー）を生成する。
    pub fn forbidden(
        validation_code: &'static str,
        message: &'static str,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            ErrorCode::AuthorizationError,
            validation_code,
            message,
            http_request_id,
        )
    }

    /// `400 Bad Request`（DTO 検証エラー）を生成する。
    pub fn bad_request(
        validation_code: &'static str,
        message: &'static str,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::DtoValidationError,
            validation_code,
            message,
            http_request_id,
        )
    }

    /// `413 Payload Too Large`（ボディサイズ上限超過）を生成する。
    pub fn payload_too_large(http_request_id: impl Into<String>) -> Self {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::DtoValidationError,
            "PAYLOAD_TOO_LARGE",
            "Request body exceeds maximum allowed size",
            http_request_id,
        )
    }

    /// `415 Unsupported Media Type`（`Content-Type` 不正）を生成する。
    pub fn unsupported_media_type(http_request_id: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::DtoValidationError,
            "UNSUPPORTED_MEDIA_TYPE",
            "Content-Type must be application/json",
            http_request_id,
        )
    }

    /// `500 Internal Server Error`（内部・整合性・DB エラー）を生成する。
    pub fn internal(
        error_code: ErrorCode,
        validation_code: &'static str,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            error_code,
            validation_code,
            "Internal server error",
            http_request_id,
        )
    }
}

impl fmt::Display for V2ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}): {}",
            self.error_code.as_str(),
            self.validation_code,
            self.message
        )
    }
}

impl ResponseError for V2ApiError {
    fn status_code(&self) -> StatusCode {
        self.status
    }

    fn error_response(&self) -> HttpResponse {
        let body: V2ErrorResponse = V2ErrorResponse {
            error_code: self.error_code.as_str().to_string(),
            validation_code: self.validation_code.clone(),
            message: self.message.clone(),
            field: self.field.clone(),
            http_request_id: self.http_request_id.clone(),
        };
        let mut response: HttpResponse = HttpResponse::build(self.status).json(body);
        response.extensions_mut().insert(self.to_rejection_record());
        response
    }
}
