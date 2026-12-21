//! 実 v2 SQLite・`FixedJstClock`・`OperationLogger` を備えたテスト環境ハーネス（`V2TestEnv`）。
//!
//! 設計ルール:
//! - `CREATE TABLE` を手書きせず、必ず `v2_core::persistence::connect_and_migrate` で
//!   `resources/db_v2/migrations/` を一時ファイル SQLite へ適用する。

#![allow(dead_code)]

use actix_web::cookie::Key;
use common::libs::auth::{hash_email, hash_password};
use server::v2::{V2AppState, V2SecurityConfig};
use sqlx::SqlitePool;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use v2_core::clock::{FixedJstClock, JstDateTime};
use v2_core::logging::{FileOperationLogger, InMemoryOperationLogger, OperationLogger};
use v2_core::persistence::{connect_and_migrate, V2SqliteConfig};

/// テストで共通使用する固定 JST 時刻文字列。
pub const DEFAULT_TEST_TIMESTAMP: &str = "2026-12-18T00:00:00.000+09:00";

/// 独立した実 v2 SQLite とログ・クロックを保持するテスト環境。
pub struct V2TestEnv {
    _temp_dir: TempDir,
    pub pool: SqlitePool,
    pub clock: Arc<FixedJstClock>,
    pub memory_logger: Option<Arc<InMemoryOperationLogger>>,
    pub log_file_path: Option<PathBuf>,
    pub state: V2AppState,
    pub session_key: Key,
}

impl V2TestEnv {
    /// `InMemoryOperationLogger` を用いるテスト環境を構築する（`cookie_secure = false`）。
    pub async fn new_in_memory(public_scheme: &str, allowed_origins: Vec<String>) -> Self {
        Self::new_in_memory_with_cookie_secure(public_scheme, allowed_origins, false).await
    }

    /// `cookie_secure` を明示指定して `InMemoryOperationLogger` のテスト環境を構築する。
    pub async fn new_in_memory_with_cookie_secure(
        public_scheme: &str,
        allowed_origins: Vec<String>,
        cookie_secure: bool,
    ) -> Self {
        let temp_dir: TempDir = TempDir::new().expect("create temp dir");
        let pool: SqlitePool = init_pool(&temp_dir).await;
        let clock: Arc<FixedJstClock> = Arc::new(FixedJstClock::new(
            JstDateTime::from_ymd_hms_millis(2026, 12, 18, 0, 0, 0, 0).expect("valid jst"),
        ));
        let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
        let logger_dyn: Arc<dyn OperationLogger> = logger.clone();
        let security: V2SecurityConfig = V2SecurityConfig::new(public_scheme, allowed_origins);
        let session_key: Key = Key::from(&[7_u8; 64]);
        let state: V2AppState = V2AppState::new(
            pool.clone(),
            clock.clone(),
            logger_dyn,
            security,
            session_key.clone(),
            cookie_secure,
        );

        Self {
            _temp_dir: temp_dir,
            pool,
            clock,
            memory_logger: Some(logger),
            log_file_path: None,
            state,
            session_key,
        }
    }

    /// 実ファイル `FileOperationLogger`（`application.jsonl`）を用いるテスト環境を構築する。
    pub async fn new_with_file_logger(public_scheme: &str, allowed_origins: Vec<String>) -> Self {
        let temp_dir: TempDir = TempDir::new().expect("create temp dir");
        let pool: SqlitePool = init_pool(&temp_dir).await;
        let clock: Arc<FixedJstClock> = Arc::new(FixedJstClock::new(
            JstDateTime::from_ymd_hms_millis(2026, 12, 18, 0, 0, 0, 0).expect("valid jst"),
        ));
        let log_file_path: PathBuf = temp_dir.path().join("logs").join("application.jsonl");
        let logger: Arc<FileOperationLogger> = Arc::new(
            FileOperationLogger::open_default(&log_file_path).expect("open file operation logger"),
        );
        let logger_dyn: Arc<dyn OperationLogger> = logger;
        let security: V2SecurityConfig = V2SecurityConfig::new(public_scheme, allowed_origins);
        let session_key: Key = Key::from(&[9_u8; 64]);
        let state: V2AppState = V2AppState::new(
            pool.clone(),
            clock.clone(),
            logger_dyn,
            security,
            session_key.clone(),
            false,
        );

        Self {
            _temp_dir: temp_dir,
            pool,
            clock,
            memory_logger: None,
            log_file_path: Some(log_file_path),
            state,
            session_key,
        }
    }

    /// `users` テーブルへテストユーザーを挿入する（メール・パスワードは本番同一関数でハッシュ化）。
    pub async fn insert_user(
        &self,
        id: i64,
        username: &str,
        email: &str,
        password: &str,
        display_name: Option<&str>,
        terminated_at: Option<&str>,
    ) {
        let email_hash: String = hash_email(email);
        let password_hash: String = hash_password(password).expect("hash password");
        let normalized_username: String = username.trim().to_lowercase();

        sqlx::query(
            "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(normalized_username)
        .bind(email_hash)
        .bind(password_hash)
        .bind(display_name)
        .bind(DEFAULT_TEST_TIMESTAMP)
        .bind(DEFAULT_TEST_TIMESTAMP)
        .bind(terminated_at)
        .execute(&self.pool)
        .await
        .expect("insert test user");
    }
}

async fn init_pool(temp_dir: &TempDir) -> SqlitePool {
    let db_path: PathBuf = temp_dir.path().join("honey_note_v2_test.db");
    let cfg: V2SqliteConfig = V2SqliteConfig::new(&db_path);
    connect_and_migrate(&cfg)
        .await
        .expect("connect and migrate v2 test db")
}
