//! リソース所有権検証ヘルパー（Phase 5 以降の API 共通）。
//!
//! 責務:
//! - 認証済みユーザー `actor_user_id` とリソース所有者 `owner_user_id` の一致を検証し、
//!   不一致時は `403 Forbidden`（`AUTHORIZATION_ERROR` / `FORBIDDEN_RESOURCE`）を返す。

use crate::v2::error::V2ApiError;
use v2_core::domain::id::UserId;

/// 認証済みユーザーが対象リソースの所有者であることを検証する。
pub fn require_owner(
    actor_user_id: UserId,
    owner_user_id: UserId,
    http_request_id: &str,
) -> Result<(), V2ApiError> {
    if actor_user_id != owner_user_id {
        return Err(V2ApiError::forbidden(
            "FORBIDDEN_RESOURCE",
            "You do not have access to this resource",
            http_request_id,
        )
        .with_actor_user_id(actor_user_id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::require_owner;
    use actix_web::http::StatusCode;
    use actix_web::ResponseError;
    use v2_core::domain::id::UserId;

    /// 同一所有者のみ許可し、他ユーザー所有リソースは 403 Forbidden で拒否すること
    #[test]
    fn allows_same_owner_and_rejects_other_owner() {
        let user_1: UserId = UserId::new(1).expect("id 1");
        let user_2: UserId = UserId::new(2).expect("id 2");

        assert!(require_owner(user_1, user_1, "req-1").is_ok());

        let err = require_owner(user_1, user_2, "req-2").expect_err("must reject");
        assert_eq!(err.status_code(), StatusCode::FORBIDDEN);
    }
}
