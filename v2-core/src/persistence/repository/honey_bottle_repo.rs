//! 物理ボトル集約リポジトリ（`HoneyBottleRepository`）。
//!
//! 責務:
//! - `honey_bottles`、`honey_bottle_product_snapshots`、`honey_bottle_flowers` の 3 テーブルを
//!   1 つの `HoneyBottle` 集約として整合的に永続化・復元する。
//! - ボトル行に対して Snapshot が欠損している場合は `DataIntegrityError` として拒否する。

use crate::clock::JstDateTime;
use crate::domain::entity::{
    HoneyBottle, HoneyBottleProductSnapshot, HoneyProduct, HoneyProductVariant, PurchaseInfo,
};
use crate::domain::id::{HoneyBottleId, UserId};
use crate::domain::values::{HoneyProductName, SerialNumber, UserManagementNumber};
use crate::error::{CoreError, DataIntegrityError};
use crate::persistence::dao::honey_bottle_dao::{self, PersistedHoneyBottleRow};
use crate::persistence::dao::snapshot_dao;
use crate::persistence::transaction::WriteTransaction;
use sqlx::pool::PoolConnection;
use sqlx::{Sqlite, SqliteConnection, SqlitePool};

/// `HoneyBottle` 集約向けリポジトリ。
#[derive(Debug, Clone)]
pub struct HoneyBottleRepository {
    pool: SqlitePool,
}

impl HoneyBottleRepository {
    /// `SqlitePool` から `HoneyBottleRepository` を生成する。
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// 既存トランザクション内で新規ボトルと 1:1 スナップショット＋花関連を挿入し、`HoneyBottle` を返す。
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_with_snapshot_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        owner_user_id: UserId,
        product: &HoneyProduct,
        variant: &HoneyProductVariant,
        beekeeper_name_jp: Option<HoneyProductName>,
        beekeeper_name_en: Option<HoneyProductName>,
        serial_number: SerialNumber,
        purchase: PurchaseInfo,
        now: JstDateTime,
    ) -> Result<HoneyBottle, CoreError> {
        let bottle_id: HoneyBottleId = honey_bottle_dao::insert_honey_bottle(
            wtx.conn(),
            owner_user_id,
            product.id(),
            variant.id(),
            serial_number,
            &purchase,
            now,
        )
        .await?;

        let snapshot: HoneyBottleProductSnapshot =
            HoneyBottleProductSnapshot::from_product_and_variant(
                bottle_id,
                product,
                variant,
                beekeeper_name_jp,
                beekeeper_name_en,
                now,
            )?;

        snapshot_dao::insert_product_snapshot(wtx.conn(), &snapshot).await?;

        let bottle: HoneyBottle = HoneyBottle::new_active(
            bottle_id,
            owner_user_id,
            product.id(),
            variant.id(),
            serial_number,
            purchase,
            snapshot,
            now,
        )?;
        Ok(bottle)
    }

    /// 既存トランザクション内で主キー `id` により `HoneyBottle` 集約を 1 件取得する。
    pub async fn find_by_id_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        bottle_id: HoneyBottleId,
    ) -> Result<Option<HoneyBottle>, CoreError> {
        find_bottle_aggregate(wtx.conn(), bottle_id).await
    }

    /// トランザクション外で主キー `id` により `HoneyBottle` 集約を 1 件取得する。
    pub async fn find_by_id_without_transaction(
        &self,
        bottle_id: HoneyBottleId,
    ) -> Result<Option<HoneyBottle>, CoreError> {
        let mut conn: PoolConnection<Sqlite> =
            self.pool.acquire().await.map_err(CoreError::from_sqlx)?;
        find_bottle_aggregate(&mut conn, bottle_id).await
    }

    /// トランザクション外で所有ユーザーの `HoneyBottle` 集約一覧を `serial_number ASC, id ASC` で取得する。
    pub async fn list_by_owner_without_transaction(
        &self,
        owner_user_id: UserId,
    ) -> Result<Vec<HoneyBottle>, CoreError> {
        let mut conn: PoolConnection<Sqlite> =
            self.pool.acquire().await.map_err(CoreError::from_sqlx)?;
        let rows: Vec<PersistedHoneyBottleRow> =
            honey_bottle_dao::list_bottle_rows_by_owner(&mut *conn, owner_user_id).await?;
        let mut bottles: Vec<HoneyBottle> = Vec::with_capacity(rows.len());
        for row in rows {
            let bottle: HoneyBottle = hydrate_bottle(&mut conn, row).await?;
            bottles.push(bottle);
        }
        Ok(bottles)
    }

    /// 既存トランザクション内でボトルの `archived_at` / `updated_at` を更新する。
    pub async fn update_archive_state_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        bottle: &HoneyBottle,
    ) -> Result<(), CoreError> {
        let affected: u64 = honey_bottle_dao::update_bottle_archive_state(
            wtx.conn(),
            bottle.id(),
            bottle.archived_at(),
            bottle.updated_at(),
        )
        .await?;
        if affected != 1 {
            return Err(DataIntegrityError::new(
                format!("honey_bottles(id={})", bottle.id().as_i64()),
                "id",
                format!("expected 1 updated row for archive state, got {affected}"),
            )
            .into());
        }
        Ok(())
    }

    /// 既存トランザクション内でボトルの `user_management_number` / `updated_at` を更新する。
    pub async fn update_management_number_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        bottle_id: HoneyBottleId,
        user_management_number: Option<&UserManagementNumber>,
        updated_at: JstDateTime,
    ) -> Result<(), CoreError> {
        let affected: u64 = honey_bottle_dao::update_bottle_management_number(
            wtx.conn(),
            bottle_id,
            user_management_number,
            updated_at,
        )
        .await?;
        if affected != 1 {
            return Err(DataIntegrityError::new(
                format!("honey_bottles(id={})", bottle_id.as_i64()),
                "id",
                format!("expected 1 updated row for management number, got {affected}"),
            )
            .into());
        }
        Ok(())
    }
}

async fn find_bottle_aggregate(
    conn: &mut SqliteConnection,
    bottle_id: HoneyBottleId,
) -> Result<Option<HoneyBottle>, CoreError> {
    let maybe_row: Option<PersistedHoneyBottleRow> =
        honey_bottle_dao::find_bottle_row_by_id(&mut *conn, bottle_id).await?;
    let Some(row) = maybe_row else {
        return Ok(None);
    };
    hydrate_bottle(conn, row).await.map(Some)
}

async fn hydrate_bottle(
    conn: &mut SqliteConnection,
    row: PersistedHoneyBottleRow,
) -> Result<HoneyBottle, CoreError> {
    let maybe_snapshot: Option<HoneyBottleProductSnapshot> =
        snapshot_dao::find_product_snapshot_by_bottle_id(conn, row.id).await?;
    let Some(snapshot) = maybe_snapshot else {
        return Err(DataIntegrityError::new(
            format!("honey_bottles(id={})", row.id.as_i64()),
            "honey_bottle_product_snapshots",
            "missing 1:1 product snapshot for persisted honey bottle",
        )
        .into());
    };

    HoneyBottle::from_persisted(
        row.id,
        row.owner_user_id,
        row.product_id,
        row.variant_id,
        row.serial_number,
        row.user_management_number,
        row.purchase,
        row.archived_at,
        row.created_at,
        row.updated_at,
        snapshot,
    )
    .map_err(CoreError::from)
}
