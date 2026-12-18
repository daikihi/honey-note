//! `UserRepository` / `user_dao` の実 SQLite 統合テスト。
//!
//! 検証対象:
//! - 有効ユーザーおよび退会済みユーザー（`terminated_at IS NOT NULL`）の読取
//! - `PersistedUser` の `Debug` 出力に `password_hash` / `email_hash` が出ないこと
//! - 破損データ（非 `+09:00` の `terminated_at`、未 Trim の `display_name`、`updated_at < created_at`）を
//!   自動修復せず `CoreError::DataIntegrity` で拒否すること

mod common;

use common::TestDb;
use v2_core::domain::id::UserId;
use v2_core::error::CoreError;
use v2_core::persistence::{PersistedUser, UserRepository};

/// 有効ユーザーと退会済みユーザーを ID・ユーザー名で取得でき、Debug 出力にハッシュが含まれないこと
#[tokio::test]
async fn finds_active_and_terminated_users_and_redacts_debug() {
    let db: TestDb = TestDb::new().await;
    let now: &str = "2026-12-18T00:00:00.000+09:00";

    sqlx::query(
        "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
         VALUES (1, 'alice', 'email_secret_hash_1', 'pw_secret_hash_1', 'Alice', ?, ?, NULL)",
    )
    .bind(now)
    .bind(now)
    .execute(&db.pool)
    .await
    .expect("insert active user");

    sqlx::query(
        "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
         VALUES (2, 'bob', 'email_secret_hash_2', 'pw_secret_hash_2', NULL, ?, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(&db.pool)
    .await
    .expect("insert terminated user");

    let repo: UserRepository = UserRepository::new(db.pool.clone());

    let alice: PersistedUser = repo
        .find_by_id_without_transaction(UserId::new(1).expect("id 1"))
        .await
        .expect("query alice")
        .expect("alice exists");
    assert_eq!(alice.username(), "alice");
    assert_eq!(alice.display_name().map(|d| d.as_str()), Some("Alice"));
    assert!(!alice.is_terminated());

    let debug_text: String = format!("{alice:?}");
    assert!(!debug_text.contains("email_secret_hash_1"));
    assert!(!debug_text.contains("pw_secret_hash_1"));
    assert!(debug_text.contains("[REDACTED]"));

    let bob: PersistedUser = repo
        .find_by_username_without_transaction("bob")
        .await
        .expect("query bob")
        .expect("bob exists");
    assert!(bob.is_terminated());
    assert_eq!(bob.display_name(), None);

    let missing: Option<PersistedUser> = repo
        .find_by_id_without_transaction(UserId::new(999).expect("id 999"))
        .await
        .expect("query missing");
    assert!(missing.is_none());
}

/// DB 上の破損した日時・表示名・時系列逆転を自動修復せず DataIntegrityError で拒否すること
#[tokio::test]
async fn rejects_corrupted_user_rows_with_data_integrity_error() {
    let db: TestDb = TestDb::new().await;
    let valid_ts: &str = "2026-12-18T00:00:00.000+09:00";
    let earlier_ts: &str = "2026-12-17T23:59:59.000+09:00";

    // 1. 非 +09:00 オフセットの terminated_at
    sqlx::query(
        "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
         VALUES (1, 'bad_tz', 'e1', 'p1', NULL, ?, ?, '2026-12-18T00:00:00.000Z')",
    )
    .bind(valid_ts)
    .bind(valid_ts)
    .execute(&db.pool)
    .await
    .expect("insert bad_tz");

    // 2. 未 Trim の display_name
    sqlx::query(
        "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
         VALUES (2, 'bad_name', 'e2', 'p2', ' Alice ', ?, ?, NULL)",
    )
    .bind(valid_ts)
    .bind(valid_ts)
    .execute(&db.pool)
    .await
    .expect("insert bad_name");

    // 3. updated_at < created_at
    sqlx::query(
        "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
         VALUES (3, 'bad_order', 'e3', 'p3', NULL, ?, ?, NULL)",
    )
    .bind(valid_ts)
    .bind(earlier_ts)
    .execute(&db.pool)
    .await
    .expect("insert bad_order");

    let repo: UserRepository = UserRepository::new(db.pool.clone());

    for raw_id in [1_i64, 2_i64, 3_i64] {
        let err: CoreError = repo
            .find_by_id_without_transaction(UserId::new(raw_id).expect("valid id"))
            .await
            .expect_err("corrupted row must fail");
        assert!(
            matches!(err, CoreError::DataIntegrity(_)),
            "expected DataIntegrity for user {raw_id}, got {err:?}"
        );
    }
}
