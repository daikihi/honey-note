//! `flowers` テーブル向け最小読取 DAO。
//!
//! 責務:
//! - Product 作成時の蜜源花 ID の実在・所有者検証に必要な最小読取を提供する。

use crate::domain::id::{FlowerId, UserId};
use crate::error::CoreError;
use sqlx::{Executor, Row, Sqlite};

/// 主キー `id` で花の所有ユーザー ID を取得する（存在しない場合は `None`）。
pub async fn find_flower_owner_by_id<'e, E>(
    executor: E,
    flower_id: FlowerId,
) -> Result<Option<UserId>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> =
        sqlx::query("SELECT id, owner_user_id FROM flowers WHERE id = ?")
            .bind(flower_id.as_i64())
            .fetch_optional(executor)
            .await
            .map_err(CoreError::from_sqlx)?;

    let Some(row) = maybe_row else {
        return Ok(None);
    };

    let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("flowers(id={raw_id})");
    let raw_owner: i64 = row.try_get("owner_user_id").map_err(CoreError::from_sqlx)?;
    let owner_user_id: UserId = UserId::from_db_i64(raw_owner, &source_location, "owner_user_id")?;
    Ok(Some(owner_user_id))
}
