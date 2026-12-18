//! HoneyNote v2 認証済みユーザー抽出子（`AuthenticatedV2User`）。
//!
//! 責務:
//! - Cookie セッションの `"v2_user"` から `UserId` を抽出し、リクエストごとに v2 DB の `users` を照会する。
//! - 未認証は `401 Unauthorized` を返す。
//! - 不正セッション・不在ユーザー・退会済み（`terminated_at IS NOT NULL`）ユーザーは
//!   **`session.purge()` で Cookie を掃除した上で `401 Unauthorized`** を返す。
//! - DB 上の破損レコード（非 `+09:00` 日時・未正規化 `display_name` 等）は自動修復せず
//!   `500 Internal Server Error`（`DATA_INTEGRITY_ERROR`）を返す。

use crate::v2::auth::session_data::{V2SessionData, V2_SESSION_KEY, V2_SESSION_VERSION};
use crate::v2::error::V2ApiError;
use crate::v2::middleware::request_context::HttpRequestContext;
use crate::v2::state::V2AppState;
use actix_session::{Session, SessionExt};
use actix_web::dev::Payload;
use actix_web::{web, Error, FromRequest, HttpRequest};
use futures_util::future::LocalBoxFuture;
use v2_core::domain::id::UserId;
use v2_core::error::{CoreError, ErrorCode};
use v2_core::persistence::{PersistedUser, UserRepository};

/// DB 照会により有効性が確認された v2 認証済みユーザー。
#[derive(Debug, Clone)]
pub struct AuthenticatedV2User {
    user: PersistedUser,
}

impl AuthenticatedV2User {
    /// ユーザー内部 ID を返す。
    pub const fn user_id(&self) -> UserId {
        self.user.id()
    }

    /// 正規化済みユーザー名を返す。
    pub fn username(&self) -> &str {
        self.user.username()
    }

    /// 表示名（未設定時は `None`）を返す。
    pub fn display_name(&self) -> Option<&str> {
        self.user.display_name().map(|name| name.as_str())
    }
}

impl FromRequest for AuthenticatedV2User {
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, _payload: &mut Payload) -> Self::Future {
        let session: Session = req.get_session();
        let state: Option<web::Data<V2AppState>> = req.app_data::<web::Data<V2AppState>>().cloned();
        let http_request_id: String = HttpRequestContext::id_from_request(req);

        Box::pin(async move {
            let session_data: V2SessionData = match session.get::<V2SessionData>(V2_SESSION_KEY) {
                Ok(Some(data)) => data,
                Ok(None) => {
                    return Err(V2ApiError::unauthorized(
                        "UNAUTHENTICATED",
                        "Authentication required",
                        http_request_id,
                    )
                    .into());
                }
                Err(_) => {
                    session.purge();
                    return Err(V2ApiError::unauthorized(
                        "INVALID_SESSION",
                        "Authentication required",
                        http_request_id,
                    )
                    .into());
                }
            };

            if session_data.version != V2_SESSION_VERSION {
                session.purge();
                return Err(V2ApiError::unauthorized(
                    "INVALID_SESSION",
                    "Authentication required",
                    http_request_id,
                )
                .into());
            }

            let Ok(user_id) = UserId::new(session_data.user_id) else {
                session.purge();
                return Err(V2ApiError::unauthorized(
                    "INVALID_SESSION",
                    "Authentication required",
                    http_request_id,
                )
                .into());
            };

            let Some(v2_state) = state else {
                return Err(V2ApiError::internal(
                    ErrorCode::DbOperationError,
                    "AUTH_STATE_UNAVAILABLE",
                    http_request_id,
                )
                .into());
            };

            let repo: UserRepository = UserRepository::new(v2_state.pool().clone());
            match repo.find_by_id_without_transaction(user_id).await {
                Ok(Some(user)) if !user.is_terminated() => Ok(Self { user }),
                Ok(Some(_)) => {
                    session.purge();
                    Err(V2ApiError::unauthorized(
                        "USER_EXPIRED",
                        "Account is no longer active",
                        http_request_id,
                    )
                    .into())
                }
                Ok(None) => {
                    session.purge();
                    Err(V2ApiError::unauthorized(
                        "UNAUTHENTICATED",
                        "Authentication required",
                        http_request_id,
                    )
                    .into())
                }
                Err(CoreError::DataIntegrity(di)) => {
                    log::error!(
                        "v2 user data integrity error during auth: location={}, field={}, http_request_id={}",
                        di.source_location,
                        di.field,
                        http_request_id
                    );
                    Err(V2ApiError::internal(
                        ErrorCode::DataIntegrityError,
                        "USER_DATA_INTEGRITY",
                        http_request_id,
                    )
                    .into())
                }
                Err(_) => Err(V2ApiError::internal(
                    ErrorCode::DbReadError,
                    "AUTH_STORE_UNAVAILABLE",
                    http_request_id,
                )
                .into()),
            }
        })
    }
}
