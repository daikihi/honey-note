//! HoneyNote v2 認証コントローラ（`/honey-note/api/v2/auth/*`）。
//!
//! 責務:
//! - `POST /login`: `StrictJson<V2LoginRequest>` で受信し、v2 DB `users` と `common::libs::auth::verify_password`
//!   で照合する。退会済み（`terminated_at IS NOT NULL`）ユーザーは拒否し、成功時のみ
//!   `session.renew()` 後に `"v2_user"` を保存する。
//! - `POST /logout`: `session.purge()` でセッション Cookie を破棄する。
//! - `GET /me`: `AuthenticatedV2User` で有効性が確認されたユーザー情報を返す。
//! - パスワードやハッシュ・メールアドレスは一切ログへ出力しない。

use crate::v2::auth::{AuthenticatedV2User, V2SessionData, V2_SESSION_KEY};
use crate::v2::error::V2ApiError;
use crate::v2::extractors::StrictJson;
use crate::v2::middleware::HttpRequestContext;
use crate::v2::state::V2AppState;
use actix_session::Session;
use actix_web::{get, post, web, HttpRequest, HttpResponse};
use common::libs::auth::{hash_password, verify_password};
use common_type::v2::auth::{V2AuthUserResponse, V2LoginRequest, V2LogoutResponse};
use std::sync::OnceLock;
use uuid::Uuid;
use v2_core::error::{CoreError, ErrorCode};
use v2_core::persistence::{PersistedUser, UserRepository};

/// ユーザー不在時のタイミング差を緩和するためのダミー bcrypt ハッシュ（本番と同一コスト）。
///
/// 初回のみランダム UUID v4 から生成してキャッシュし、`web::block` 内から参照する。
/// どの実アカウントにも属さず、照合結果は必ず破棄して 401 を返す。
fn dummy_password_hash() -> &'static str {
    static DUMMY_HASH: OnceLock<String> = OnceLock::new();
    DUMMY_HASH
        .get_or_init(|| {
            let sentinel: String = Uuid::new_v4().to_string();
            hash_password(&sentinel).expect("bcrypt default cost hashing must succeed")
        })
        .as_str()
}

/// v2 ログイン（`POST /honey-note/api/v2/auth/login`）。
#[post("/auth/login")]
pub async fn login(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    payload: StrictJson<V2LoginRequest>,
    session: Session,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let credentials: V2LoginRequest = payload.into_inner();
    let normalized_username: String = credentials.username.trim().to_lowercase();

    if normalized_username.is_empty() || credentials.password.is_empty() {
        return Err(V2ApiError::unauthorized(
            "INVALID_CREDENTIALS",
            "Invalid username or password",
            http_request_id,
        ));
    }

    let repo: UserRepository = UserRepository::new(state.pool().clone());
    let maybe_user: Option<PersistedUser> = repo
        .find_by_username_without_transaction(&normalized_username)
        .await
        .map_err(|err: CoreError| match err {
            CoreError::DataIntegrity(di) => {
                // 機密値を含めず、破損箇所（テーブル行・カラム）のみサーバー側ログへ記録する。
                log::error!(
                    "v2 user data integrity error during login: location={}, field={}, http_request_id={}",
                    di.source_location,
                    di.field,
                    http_request_id
                );
                V2ApiError::internal(
                    ErrorCode::DataIntegrityError,
                    "USER_DATA_INTEGRITY",
                    &http_request_id,
                )
            }
            _ => V2ApiError::internal(
                ErrorCode::DbReadError,
                "AUTH_STORE_UNAVAILABLE",
                &http_request_id,
            ),
        })?;

    // ユーザー不在時にも本番と同一コストの bcrypt 検証を実行し、処理時間差による存在判別を防ぐ。
    let Some(user) = maybe_user else {
        let password_owned: String = credentials.password;
        let _ = web::block(move || verify_password(&password_owned, dummy_password_hash())).await;
        return Err(V2ApiError::unauthorized(
            "INVALID_CREDENTIALS",
            "Invalid username or password",
            http_request_id,
        ));
    };

    // bcrypt は CPU 負荷が高いため、Actix 非同期ワーカーをブロックしないよう web::block へ逃がす。
    let password_owned: String = credentials.password;
    let password_hash_owned: String = user.password_hash().to_string();
    let verified: bool = web::block(move || verify_password(&password_owned, &password_hash_owned))
        .await
        .map_err(|_| {
            V2ApiError::internal(
                ErrorCode::DbOperationError,
                "PASSWORD_VERIFY_FAILED",
                &http_request_id,
            )
        })?
        .map_err(|_| {
            V2ApiError::internal(
                ErrorCode::DataIntegrityError,
                "PASSWORD_VERIFY_FAILED",
                &http_request_id,
            )
        })?;

    if !verified {
        return Err(V2ApiError::unauthorized(
            "INVALID_CREDENTIALS",
            "Invalid username or password",
            http_request_id,
        ));
    }

    if user.is_terminated() {
        session.purge();
        return Err(V2ApiError::unauthorized(
            "USER_EXPIRED",
            "Account is no longer active",
            http_request_id,
        ));
    }

    let session_data: V2SessionData =
        V2SessionData::new(user.id().as_i64(), user.username().to_string());
    session.renew();
    session.insert(V2_SESSION_KEY, session_data).map_err(|_| {
        V2ApiError::internal(
            ErrorCode::DbOperationError,
            "SESSION_WRITE_FAILED",
            &http_request_id,
        )
    })?;

    let body: V2AuthUserResponse = V2AuthUserResponse {
        user_id: user.id().as_i64(),
        username: user.username().to_string(),
        display_name: user.display_name().map(|name| name.as_str().to_string()),
    };
    Ok(HttpResponse::Ok().json(body))
}

/// v2 ログアウト（`POST /honey-note/api/v2/auth/logout`）。
///
/// v2 専用セッション Cookie（`honey_note_v2_session`）のみを破棄し、v1 セッションには影響しない。
#[post("/auth/logout")]
pub async fn logout(session: Session) -> HttpResponse {
    session.purge();
    HttpResponse::Ok().json(V2LogoutResponse { logged_out: true })
}

/// v2 現在の認証済みユーザー取得（`GET /honey-note/api/v2/auth/me`）。
#[get("/auth/me")]
pub async fn me(user: AuthenticatedV2User) -> HttpResponse {
    let body: V2AuthUserResponse = V2AuthUserResponse {
        user_id: user.user_id().as_i64(),
        username: user.username().to_string(),
        display_name: user.display_name().map(|name| name.to_string()),
    };
    HttpResponse::Ok().json(body)
}

#[cfg(test)]
mod tests {
    use super::dummy_password_hash;
    use common::libs::auth::verify_password;

    /// 不在ユーザー用のダミーハッシュが有効な bcrypt 形式として検証実行でき false を返すこと
    #[test]
    fn dummy_password_hash_is_valid_bcrypt_and_returns_false() {
        let hash: &str = dummy_password_hash();
        let verified: bool = verify_password("arbitrary-input-value", hash).expect("valid bcrypt");
        assert!(!verified);
        // 2 回目以降は同一キャッシュ値が返ること
        assert_eq!(dummy_password_hash(), hash);
    }
}
