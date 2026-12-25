//! `honey_bottles` テーブル向け DAO。
//!
//! 責務:
//! - 物理ボトル行の INSERT / SELECT / 明示 UPDATE を行う。
//! - `INSERT OR REPLACE` は一切使用しない。

use crate::clock::JstDateTime;
use crate::domain::entity::PurchaseInfo;
use crate::domain::id::{HoneyBottleId, ProductId, UserId, VariantId};
use crate::domain::values::{PurchaseDate, PurchasePlace, SerialNumber, UserManagementNumber};
use crate::error::CoreError;
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// `honey_bottles` テーブル 1 行分の厳格検証済みレコード（Snapshot 結合前の行モデル）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedHoneyBottleRow {
    pub id: HoneyBottleId,
    pub owner_user_id: UserId,
    pub product_id: ProductId,
    pub variant_id: VariantId,
    pub serial_number: SerialNumber,
    pub user_management_number: Option<UserManagementNumber>,
    pub purchase: PurchaseInfo,
    pub archived_at: Option<JstDateTime>,
    pub created_at: JstDateTime,
    pub updated_at: JstDateTime,
}

/// `honey_bottles` へ新規 `Active` ボトルを 1 行挿入し、採番された `HoneyBottleId` を返す。
pub async fn insert_honey_bottle(
    conn: &mut SqliteConnection,
    owner_user_id: UserId,
    product_id: ProductId,
    variant_id: VariantId,
    serial_number: SerialNumber,
    purchase: &PurchaseInfo,
    now: JstDateTime,
) -> Result<HoneyBottleId, CoreError> {
    let serial_i64: i64 = serial_number.to_db_i64()?;
    let purchased_on_str: Option<String> = purchase.purchased_on.map(PurchaseDate::to_yyyy_mm_dd);
    let now_str: String = now.to_rfc3339_millis();

    let raw_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, user_management_number, \
          purchased_on, purchase_place, archived_at, created_at, updated_at) \
         VALUES (?, ?, ?, ?, NULL, ?, ?, NULL, ?, ?) \
         RETURNING id",
    )
    .bind(owner_user_id.as_i64())
    .bind(product_id.as_i64())
    .bind(variant_id.as_i64())
    .bind(serial_i64)
    .bind(purchased_on_str.as_deref())
    .bind(purchase.purchase_place.as_ref().map(PurchasePlace::as_str))
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    HoneyBottleId::from_db_i64(raw_id, "honey_bottles", "id").map_err(CoreError::from)
}

/// 主キー `id` で `honey_bottles` 行を 1 件取得する（所有者フィルタなし）。
pub async fn find_bottle_row_by_id<'e, E>(
    executor: E,
    bottle_id: HoneyBottleId,
) -> Result<Option<PersistedHoneyBottleRow>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, product_id, variant_id, serial_number, \
                user_management_number, purchased_on, purchase_place, \
                archived_at, created_at, updated_at \
         FROM honey_bottles \
         WHERE id = ?",
    )
    .bind(bottle_id.as_i64())
    .fetch_optional(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    maybe_row.map(decode_bottle_row).transpose()
}

/// 所有ユーザー ID で `honey_bottles` 一覧を `serial_number ASC, id ASC` で取得する。
pub async fn list_bottle_rows_by_owner<'e, E>(
    executor: E,
    owner_user_id: UserId,
) -> Result<Vec<PersistedHoneyBottleRow>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows: Vec<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, product_id, variant_id, serial_number, \
                user_management_number, purchased_on, purchase_place, \
                archived_at, created_at, updated_at \
         FROM honey_bottles \
         WHERE owner_user_id = ? \
         ORDER BY serial_number ASC, id ASC",
    )
    .bind(owner_user_id.as_i64())
    .fetch_all(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    rows.into_iter().map(decode_bottle_row).collect()
}

/// ボトルの `archived_at` および `updated_at` を明示的に `UPDATE` する。
pub async fn update_bottle_archive_state(
    conn: &mut SqliteConnection,
    bottle_id: HoneyBottleId,
    archived_at: Option<JstDateTime>,
    updated_at: JstDateTime,
) -> Result<u64, CoreError> {
    let archived_str: Option<String> = archived_at.map(JstDateTime::to_rfc3339_millis);
    let updated_str: String = updated_at.to_rfc3339_millis();

    let result = sqlx::query(
        "UPDATE honey_bottles SET archived_at = ?, updated_at = ? WHERE id = ?",
    )
    .bind(archived_str.as_deref())
    .bind(&updated_str)
    .bind(bottle_id.as_i64())
    .execute(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    Ok(result.rows_affected())
}

/// ボトルの `user_management_number` および `updated_at` を明示的に `UPDATE` する。
pub async fn update_bottle_management_number(
    conn: &mut SqliteConnection,
    bottle_id: HoneyBottleId,
    user_management_number: Option<&UserManagementNumber>,
    updated_at: JstDateTime,
) -> Result<u64, CoreError> {
    let updated_str: String = updated_at.to_rfc3339_millis();

    let result = sqlx::query(
        "UPDATE honey_bottles SET user_management_number = ?, updated_at = ? WHERE id = ?",
    )
    .bind(user_management_number.map(UserManagementNumber::as_str))
    .bind(&updated_str)
    .bind(bottle_id.as_i64())
    .execute(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    Ok(result.rows_affected())
}

fn decode_bottle_row(row: sqlx::sqlite::SqliteRow) -> Result<PersistedHoneyBottleRow, CoreError> {
    let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("honey_bottles(id={raw_id})");
    let id: HoneyBottleId = HoneyBottleId::from_db_i64(raw_id, &source_location, "id")?;

    let raw_owner: i64 = row.try_get("owner_user_id").map_err(CoreError::from_sqlx)?;
    let owner_user_id: UserId = UserId::from_db_i64(raw_owner, &source_location, "owner_user_id")?;

    let raw_product_id: i64 = row.try_get("product_id").map_err(CoreError::from_sqlx)?;
    let product_id: ProductId =
        ProductId::from_db_i64(raw_product_id, &source_location, "product_id")?;

    let raw_variant_id: i64 = row.try_get("variant_id").map_err(CoreError::from_sqlx)?;
    let variant_id: VariantId =
        VariantId::from_db_i64(raw_variant_id, &source_location, "variant_id")?;

    let raw_serial: i64 = row.try_get("serial_number").map_err(CoreError::from_sqlx)?;
    let serial_number: SerialNumber =
        SerialNumber::from_db_i64(raw_serial, &source_location, "serial_number")?;

    let raw_mgmt: Option<String> = row
        .try_get("user_management_number")
        .map_err(CoreError::from_sqlx)?;
    let user_management_number: Option<UserManagementNumber> = match raw_mgmt {
        Some(raw) => Some(UserManagementNumber::from_db_str(
            &raw,
            &source_location,
            "user_management_number",
        )?),
        None => None,
    };

    let raw_purchased_on: Option<String> =
        row.try_get("purchased_on").map_err(CoreError::from_sqlx)?;
    let purchased_on: Option<PurchaseDate> = match raw_purchased_on {
        Some(raw) => Some(PurchaseDate::from_db_str(
            &raw,
            &source_location,
            "purchased_on",
        )?),
        None => None,
    };

    let raw_purchase_place: Option<String> = row
        .try_get("purchase_place")
        .map_err(CoreError::from_sqlx)?;
    let purchase_place: Option<PurchasePlace> = match raw_purchase_place {
        Some(raw) => Some(PurchasePlace::from_db_str(
            &raw,
            &source_location,
            "purchase_place",
        )?),
        None => None,
    };

    let raw_archived_at: Option<String> =
        row.try_get("archived_at").map_err(CoreError::from_sqlx)?;
    let archived_at: Option<JstDateTime> = match raw_archived_at {
        Some(raw) => Some(JstDateTime::from_db_str(
            &raw,
            &source_location,
            "archived_at",
        )?),
        None => None,
    };

    let raw_created_at: String = row.try_get("created_at").map_err(CoreError::from_sqlx)?;
    let created_at: JstDateTime =
        JstDateTime::from_db_str(&raw_created_at, &source_location, "created_at")?;

    let raw_updated_at: String = row.try_get("updated_at").map_err(CoreError::from_sqlx)?;
    let updated_at: JstDateTime =
        JstDateTime::from_db_str(&raw_updated_at, &source_location, "updated_at")?;

    Ok(PersistedHoneyBottleRow {
        id,
        owner_user_id,
        product_id,
        variant_id,
        serial_number,
        user_management_number,
        purchase: PurchaseInfo {
            purchased_on,
            purchase_place,
        },
        archived_at,
        created_at,
        updated_at,
    })
}
