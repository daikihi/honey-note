//! `users` テーブル向け DAO（Data Access Object）。
//!
//! 責務:
//! - SQLite `users` 行の取得と、`PersistedUser` への厳格な型変換・不変条件検証を行う。
//! - DB 上の不正値（`id <= 0`、空文字列、非 `+09:00` 日時、未正規化 `display_name`）は
//!   自動修復せず `CoreError::DataIntegrity` として拒否する。
//! - `Debug` 出力では `password_hash` および `email_hash` をマスクし、誤ログ流出を防止する。

use crate::clock::JstDateTime;
use crate::domain::id::UserId;
use crate::domain::values::DisplayName;
use crate::error::{CoreError, DataIntegrityError};
use sqlx::{Executor, Row, Sqlite};
use std::fmt;

/// `users` テーブルから復元された認証・失効判定用ユーザーレコード。
#[derive(Clone, PartialEq, Eq)]
pub struct PersistedUser {
    id: UserId,
    username: String,
    email_hash: String,
    password_hash: String,
    display_name: Option<DisplayName>,
    created_at: JstDateTime,
    updated_at: JstDateTime,
    terminated_at: Option<JstDateTime>,
}

impl fmt::Debug for PersistedUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersistedUser")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("email_hash", &"[REDACTED]")
            .field("password_hash", &"[REDACTED]")
            .field("display_name", &self.display_name)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("terminated_at", &self.terminated_at)
            .finish()
    }
}

impl PersistedUser {
    /// ユーザー内部 ID を返す。
    pub const fn id(&self) -> UserId {
        self.id
    }

    /// 小文字正規化済みログインユーザー名を返す。
    pub fn username(&self) -> &str {
        &self.username
    }

    /// SHA-256 ハッシュ化済みメールアドレスを返す。
    pub fn email_hash(&self) -> &str {
        &self.email_hash
    }

    /// bcrypt ハッシュ化済みパスワードを返す。
    pub fn password_hash(&self) -> &str {
        &self.password_hash
    }

    /// 表示名（未設定時は `None`）を返す。
    pub fn display_name(&self) -> Option<&DisplayName> {
        self.display_name.as_ref()
    }

    /// 作成日時（JST）を返す。
    pub const fn created_at(&self) -> JstDateTime {
        self.created_at
    }

    /// 更新日時（JST）を返す。
    pub const fn updated_at(&self) -> JstDateTime {
        self.updated_at
    }

    /// 退会・失効日時（JST、有効ユーザーは `None`）を返す。
    pub const fn terminated_at(&self) -> Option<JstDateTime> {
        self.terminated_at
    }

    /// 退会・失効済み（`terminated_at` が設定済み）かどうかを返す。
    pub const fn is_terminated(&self) -> bool {
        self.terminated_at.is_some()
    }
}

/// `users` 行の 1 レコードを厳格検証して `PersistedUser` へ変換する。
fn decode_user_row(row: sqlx::sqlite::SqliteRow) -> Result<PersistedUser, CoreError> {
    let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("users(id={raw_id})");
    let id: UserId = UserId::from_db_i64(raw_id, &source_location, "id")?;

    let username: String = row.try_get("username").map_err(CoreError::from_sqlx)?;
    require_non_empty(&username, &source_location, "username")?;

    let email_hash: String = row.try_get("email_hash").map_err(CoreError::from_sqlx)?;
    require_non_empty(&email_hash, &source_location, "email_hash")?;

    let password_hash: String = row.try_get("password_hash").map_err(CoreError::from_sqlx)?;
    require_non_empty(&password_hash, &source_location, "password_hash")?;

    let raw_display_name: Option<String> =
        row.try_get("display_name").map_err(CoreError::from_sqlx)?;
    let display_name: Option<DisplayName> = match raw_display_name {
        Some(raw) => Some(DisplayName::from_db_str(
            &raw,
            &source_location,
            "display_name",
        )?),
        None => None,
    };

    let raw_created_at: String = row.try_get("created_at").map_err(CoreError::from_sqlx)?;
    let created_at: JstDateTime =
        JstDateTime::from_db_str(&raw_created_at, &source_location, "created_at")?;

    let raw_updated_at: String = row.try_get("updated_at").map_err(CoreError::from_sqlx)?;
    let updated_at: JstDateTime =
        JstDateTime::from_db_str(&raw_updated_at, &source_location, "updated_at")?;

    if updated_at < created_at {
        return Err(DataIntegrityError::new(
            &source_location,
            "updated_at",
            "updated_at must not be earlier than created_at",
        )
        .into());
    }

    let raw_terminated_at: Option<String> =
        row.try_get("terminated_at").map_err(CoreError::from_sqlx)?;
    let terminated_at: Option<JstDateTime> = match raw_terminated_at {
        Some(raw) => Some(JstDateTime::from_db_str(
            &raw,
            &source_location,
            "terminated_at",
        )?),
        None => None,
    };

    Ok(PersistedUser {
        id,
        username,
        email_hash,
        password_hash,
        display_name,
        created_at,
        updated_at,
        terminated_at,
    })
}

fn require_non_empty(
    value: &str,
    source_location: &str,
    field: &str,
) -> Result<(), DataIntegrityError> {
    if value.is_empty() {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            format!("persisted {field} must not be empty"),
        ));
    }
    Ok(())
}

/// 主キー `id` でユーザーを 1 件取得する（退会済みユーザーも含めて返す）。
pub async fn find_user_by_id<'e, E>(
    executor: E,
    user_id: UserId,
) -> Result<Option<PersistedUser>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, username, email_hash, password_hash, display_name, \
                created_at, updated_at, terminated_at \
         FROM users \
         WHERE id = ?",
    )
    .bind(user_id.as_i64())
    .fetch_optional(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    maybe_row.map(decode_user_row).transpose()
}

/// 正規化済み `username` でユーザーを 1 件取得する（退会済みユーザーも含めて返す）。
pub async fn find_user_by_username<'e, E>(
    executor: E,
    username: &str,
) -> Result<Option<PersistedUser>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, username, email_hash, password_hash, display_name, \
                created_at, updated_at, terminated_at \
         FROM users \
         WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    maybe_row.map(decode_user_row).transpose()
}
