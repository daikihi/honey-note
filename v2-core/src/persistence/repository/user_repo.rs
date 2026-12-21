//! ユーザーリポジトリ（`UserRepository`）。
//!
//! 責務:
//! - 設計仕様 §6.1 の命名規約に従い、明示トランザクションを渡さない読取を
//!   `*_without_transaction` として提供する。
//! - 退会済み（`terminated_at IS NOT NULL`）のレコードもそのまま返し、
//!   失効判定・セッション破棄の業務判断は呼び出し側（認証抽出子／UseCase）に委ねる。

use crate::domain::id::UserId;
use crate::error::CoreError;
use crate::persistence::dao::{find_user_by_id, find_user_by_username, PersistedUser};
use sqlx::SqlitePool;

/// `users` テーブルに対する汎用永続化リポジトリ。
#[derive(Debug, Clone)]
pub struct UserRepository {
    pool: SqlitePool,
}

impl UserRepository {
    /// 既存の v2 `SqlitePool` から `UserRepository` を生成する。
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// 明示トランザクションなしで `UserId` によりユーザーを検索する。
    pub async fn find_by_id_without_transaction(
        &self,
        user_id: UserId,
    ) -> Result<Option<PersistedUser>, CoreError> {
        find_user_by_id(&self.pool, user_id).await
    }

    /// 明示トランザクションなしで正規化済み `username` によりユーザーを検索する。
    pub async fn find_by_username_without_transaction(
        &self,
        username: &str,
    ) -> Result<Option<PersistedUser>, CoreError> {
        find_user_by_username(&self.pool, username).await
    }
}
