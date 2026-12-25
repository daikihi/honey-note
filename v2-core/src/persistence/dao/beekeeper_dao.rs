//! `beekeepers` テーブル向け最小読取 DAO。
//!
//! 責務:
//! - Product 作成時の養蜂家実在・所有者検証、および Bottle Snapshot 生成時の
//!   養蜂家名（`name_jp` / `name_en`）コピー用の読取を提供する。
//! - DB 上の不正値は自動修復せず `CoreError::DataIntegrity` として拒否する。

use crate::domain::id::{BeekeeperId, UserId};
use crate::domain::values::HoneyProductName;
use crate::error::CoreError;
use sqlx::{Executor, Row, Sqlite};

/// Snapshot 複製および所有者検証に必要な養蜂家サマリレコード。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedBeekeeperSummary {
    id: BeekeeperId,
    owner_user_id: UserId,
    name_jp: HoneyProductName,
    name_en: Option<HoneyProductName>,
}

impl PersistedBeekeeperSummary {
    pub const fn id(&self) -> BeekeeperId {
        self.id
    }

    pub const fn owner_user_id(&self) -> UserId {
        self.owner_user_id
    }

    pub fn name_jp(&self) -> &HoneyProductName {
        &self.name_jp
    }

    pub fn name_en(&self) -> Option<&HoneyProductName> {
        self.name_en.as_ref()
    }
}

/// 主キー `id` で養蜂家の所有者・名称サマリを 1 件取得する。
pub async fn find_beekeeper_summary_by_id<'e, E>(
    executor: E,
    beekeeper_id: BeekeeperId,
) -> Result<Option<PersistedBeekeeperSummary>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, name_jp, name_en \
         FROM beekeepers \
         WHERE id = ?",
    )
    .bind(beekeeper_id.as_i64())
    .fetch_optional(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    let Some(row) = maybe_row else {
        return Ok(None);
    };

    let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("beekeepers(id={raw_id})");
    let id: BeekeeperId = BeekeeperId::from_db_i64(raw_id, &source_location, "id")?;

    let raw_owner: i64 = row.try_get("owner_user_id").map_err(CoreError::from_sqlx)?;
    let owner_user_id: UserId = UserId::from_db_i64(raw_owner, &source_location, "owner_user_id")?;

    let raw_name_jp: String = row.try_get("name_jp").map_err(CoreError::from_sqlx)?;
    let name_jp: HoneyProductName =
        HoneyProductName::from_db_str(&raw_name_jp, &source_location, "name_jp")?;

    let raw_name_en: Option<String> = row.try_get("name_en").map_err(CoreError::from_sqlx)?;
    let name_en: Option<HoneyProductName> = match raw_name_en {
        Some(raw) => Some(HoneyProductName::from_db_str(
            &raw,
            &source_location,
            "name_en",
        )?),
        None => None,
    };

    Ok(Some(PersistedBeekeeperSummary {
        id,
        owner_user_id,
        name_jp,
        name_en,
    }))
}
