//! HoneyNote v2 HTTP エラー表現（`V2ApiError`）と拒否ログ連携レコード（`V2RejectionRecord`）。
//!
//! 責務:
//! - 認証・認可・DTO 検証・競合・不在・DB 整合性エラーを統一された `V2ErrorResponse` JSON へ変換する。
//! - レスポンスの extensions へ `V2RejectionRecord` を添付し、`RequestLoggingMiddleware` が
//!   重複なく 1 回だけ `request.rejected` を記録できるようにする。
//! - 他ユーザー所有リソースへのアクセス（`CoreError::Authorization`）は存在推測防止のため
//!   HTTP 応答としては `404 Not Found`（`NOT_FOUND_ERROR` / `RESOURCE_NOT_FOUND`）へ統一する
//!   （サーバー側 `OperationLogger` には UseCase 側で `AUTHORIZATION_ERROR` / `OWNERSHIP_MISMATCH` を記録済み）。
//! - `message` および `reason` には生のリクエストボディ値・`serde_json::Error` 生文字列・
//!   DB 制約名・ヘッダ値・Cookie・パスワード・ハッシュ等の機密情報を一切含めない。

use actix_web::http::StatusCode;
use actix_web::{HttpResponse, ResponseError};
use common_type::v2::common::V2ErrorResponse;
use std::fmt;
use v2_core::domain::id::UserId;
use v2_core::error::{CoreError, DomainValidationError, ErrorCode};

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

    /// `404 Not Found`（リソース不在・または存在推測防止用の統一応答）を生成する。
    pub fn not_found(
        validation_code: &'static str,
        message: &'static str,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            ErrorCode::NotFoundError,
            validation_code,
            message,
            http_request_id,
        )
    }

    /// `409 Conflict`（既存データ・状態競合エラー）を生成する。
    pub fn conflict(
        validation_code: impl Into<String>,
        message: &'static str,
        http_request_id: impl Into<String>,
    ) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            ErrorCode::ConflictError,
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

    /// Presentation 層（`RequestAdapter`）での Domain VO 変換失敗を安全な `400 Bad Request` へ変換する。
    ///
    /// 生の入力値を含みうる `DomainValidationError.message` は直接露出せず、
    /// 機械判別コード（`code`）に基づく固定メッセージのみを返却する。
    pub fn from_adapter_validation(
        err: DomainValidationError,
        http_request_id: impl Into<String>,
    ) -> Self {
        let safe_message: &'static str = safe_domain_validation_message(&err.code);
        Self::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::DtoValidationError,
            err.code,
            safe_message,
            http_request_id,
        )
        .with_field(err.field)
    }

    /// UseCase が返した `CoreError` を安全な HTTP エラーレスポンスへ変換する。
    ///
    /// - `CoreError::NotFound` および `CoreError::Authorization` は、ID 存在推測防止のため
    ///   いずれも同一の `404 Not Found`（`NOT_FOUND_ERROR` / `RESOURCE_NOT_FOUND`）を返す。
    /// - `CoreError::Conflict` は内部詳細を隠した `409 Conflict`（`CONFLICT_ERROR`）を返す。
    pub fn from_core_error(
        err: CoreError,
        actor_user_id: UserId,
        http_request_id: impl Into<String>,
    ) -> Self {
        let req_id: String = http_request_id.into();
        match err {
            CoreError::NotFound(_) | CoreError::Authorization(_) => {
                Self::not_found("RESOURCE_NOT_FOUND", "Resource not found", req_id)
                    .with_actor_user_id(actor_user_id)
            }
            CoreError::Conflict(conflict) => {
                let safe_msg: &'static str = safe_conflict_message(&conflict.code);
                let mut api_err: Self =
                    Self::conflict(conflict.code, safe_msg, req_id).with_actor_user_id(actor_user_id);
                if let Some(field) = conflict.field {
                    api_err = api_err.with_field(field);
                }
                api_err
            }
            CoreError::DomainValidation(dv) => {
                let safe_msg: &'static str = safe_domain_validation_message(&dv.code);
                Self::new(
                    StatusCode::BAD_REQUEST,
                    ErrorCode::DomainValidationError,
                    dv.code,
                    safe_msg,
                    req_id,
                )
                .with_field(dv.field)
                .with_actor_user_id(actor_user_id)
            }
            CoreError::DataIntegrity(di) => {
                log::error!(
                    "v2 data integrity error: location={}, field={}, http_request_id={}",
                    di.source_location,
                    di.field,
                    req_id
                );
                Self::internal(ErrorCode::DataIntegrityError, "DATA_INTEGRITY_ERROR", req_id)
                    .with_actor_user_id(actor_user_id)
            }
            other => {
                let code: ErrorCode = other.error_code();
                log::error!(
                    "v2 internal core error: error_code={}, http_request_id={}",
                    code.as_str(),
                    req_id
                );
                Self::internal(code, "INTERNAL_ERROR", req_id).with_actor_user_id(actor_user_id)
            }
        }
    }
}

fn safe_conflict_message(code: &str) -> &'static str {
    match code {
        "IDEMPOTENCY_CONFLICT" => "Request conflicts with a previous request",
        "DUPLICATE_USER_MANAGEMENT_NUMBER" => "User management number is already in use",
        "ARCHIVED_BOTTLE_IMMUTABLE" => "Archived honey bottle cannot be edited",
        _ => "Request conflicts with current resource state",
    }
}

fn safe_domain_validation_message(code: &str) -> &'static str {
    match code {
        "INVALID_UUID_V4" => "Field must be a valid UUID v4",
        "INVALID_DATE_FORMAT" | "INVALID_DATE" | "YEAR_OUT_OF_RANGE" => {
            "Field must be a valid YYYY-MM-DD date"
        }
        "EMPTY_VALUE" | "BLANK_TEXT" => "Field must not be empty",
        "TOO_LONG" | "MAX_LENGTH_EXCEEDED" => "Field exceeds maximum allowed length",
        "CONTROL_CHAR_FORBIDDEN" | "NEWLINE_FORBIDDEN" | "NUL_BYTE_FORBIDDEN" => {
            "Field contains forbidden control characters"
        }
        "OUT_OF_RANGE" | "ZERO_VALUE" => "Field value is out of allowed range",
        "INVALID_ID" | "NON_POSITIVE_ID" => "Identifier must be a positive integer",
        _ => "Invalid field value",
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
