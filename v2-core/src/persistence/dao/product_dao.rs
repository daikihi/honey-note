//! `honey_products` および `honey_product_flowers` テーブル向け DAO。
//!
//! 責務:
//! - 商品マスターと蜜源花関連の INSERT / SELECT および厳格な DB 復元検証を行う。
//! - `INSERT OR REPLACE` は一切使用しない。

use crate::clock::JstDateTime;
use crate::domain::command::CreateProductCommand;
use crate::domain::entity::HoneyProduct;
use crate::domain::id::{BeekeeperId, FlowerId, ProductId, UserId};
use crate::domain::values::{BottleMemoBody, HoneyProductName, SingleLineText};
use crate::error::CoreError;
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// `honey_products` と `honey_product_flowers` へ新規商品を挿入し、採番された `ProductId` を返す。
pub async fn insert_product(
    conn: &mut SqliteConnection,
    owner_user_id: UserId,
    cmd: &CreateProductCommand,
    now: JstDateTime,
) -> Result<ProductId, CoreError> {
    let now_str: String = now.to_rfc3339_millis();
    let raw_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products \
         (owner_user_id, name_jp, name_en, beekeeper_id, honey_type, \
          origin_country, origin_region, origin_city, note, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         RETURNING id",
    )
    .bind(owner_user_id.as_i64())
    .bind(cmd.name_jp().as_str())
    .bind(cmd.name_en().map(HoneyProductName::as_str))
    .bind(cmd.beekeeper_id().map(BeekeeperId::as_i64))
    .bind(cmd.honey_type().map(SingleLineText::as_str))
    .bind(cmd.origin_country().map(SingleLineText::as_str))
    .bind(cmd.origin_region().map(SingleLineText::as_str))
    .bind(cmd.origin_city().map(SingleLineText::as_str))
    .bind(cmd.note().map(BottleMemoBody::as_str))
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    let product_id: ProductId = ProductId::from_db_i64(raw_id, "honey_products", "id")?;

    for flower_id in cmd.flower_ids() {
        sqlx::query("INSERT INTO honey_product_flowers (product_id, flower_id) VALUES (?, ?)")
            .bind(product_id.as_i64())
            .bind(flower_id.as_i64())
            .execute(&mut *conn)
            .await
            .map_err(CoreError::from_sqlx)?;
    }

    Ok(product_id)
}

/// 主キー `id` で `honey_products` と関連花 ID を 1 件取得する（所有者フィルタなし）。
pub async fn find_product_by_id(
    conn: &mut SqliteConnection,
    product_id: ProductId,
) -> Result<Option<HoneyProduct>, CoreError> {
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, name_jp, name_en, beekeeper_id, honey_type, \
                origin_country, origin_region, origin_city, note, created_at, updated_at \
         FROM honey_products \
         WHERE id = ?",
    )
    .bind(product_id.as_i64())
    .fetch_optional(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    let Some(row) = maybe_row else {
        return Ok(None);
    };

    let flower_ids: Vec<FlowerId> = list_product_flower_ids(&mut *conn, product_id).await?;
    decode_product_row(row, flower_ids).map(Some)
}

/// 所有ユーザー ID で `honey_products` 一覧を `id ASC` で取得する。
pub async fn list_products_by_owner(
    conn: &mut SqliteConnection,
    owner_user_id: UserId,
) -> Result<Vec<HoneyProduct>, CoreError> {
    let rows: Vec<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, name_jp, name_en, beekeeper_id, honey_type, \
                origin_country, origin_region, origin_city, note, created_at, updated_at \
         FROM honey_products \
         WHERE owner_user_id = ? \
         ORDER BY id ASC",
    )
    .bind(owner_user_id.as_i64())
    .fetch_all(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    let mut products: Vec<HoneyProduct> = Vec::with_capacity(rows.len());
    for row in rows {
        let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
        let source_location: String = format!("honey_products(id={raw_id})");
        let product_id: ProductId = ProductId::from_db_i64(raw_id, &source_location, "id")?;
        let flower_ids: Vec<FlowerId> = list_product_flower_ids(&mut *conn, product_id).await?;
        let product: HoneyProduct = decode_product_row(row, flower_ids)?;
        products.push(product);
    }

    Ok(products)
}

/// `honey_product_flowers` から指定商品に紐づく花 ID を昇順で取得する。
pub async fn list_product_flower_ids<'e, E>(
    executor: E,
    product_id: ProductId,
) -> Result<Vec<FlowerId>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows: Vec<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT flower_id FROM honey_product_flowers WHERE product_id = ? ORDER BY flower_id ASC",
    )
    .bind(product_id.as_i64())
    .fetch_all(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    let source_location: String = format!("honey_product_flowers(product_id={})", product_id.as_i64());
    let mut ids: Vec<FlowerId> = Vec::with_capacity(rows.len());
    for row in rows {
        let raw_flower_id: i64 = row.try_get("flower_id").map_err(CoreError::from_sqlx)?;
        let flower_id: FlowerId =
            FlowerId::from_db_i64(raw_flower_id, &source_location, "flower_id")?;
        ids.push(flower_id);
    }
    Ok(ids)
}

fn decode_product_row(
    row: sqlx::sqlite::SqliteRow,
    flower_ids: Vec<FlowerId>,
) -> Result<HoneyProduct, CoreError> {
    let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("honey_products(id={raw_id})");
    let id: ProductId = ProductId::from_db_i64(raw_id, &source_location, "id")?;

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

    let raw_beekeeper_id: Option<i64> = row.try_get("beekeeper_id").map_err(CoreError::from_sqlx)?;
    let beekeeper_id: Option<BeekeeperId> = match raw_beekeeper_id {
        Some(raw) => Some(BeekeeperId::from_db_i64(
            raw,
            &source_location,
            "beekeeper_id",
        )?),
        None => None,
    };

    let honey_type: Option<SingleLineText> =
        decode_opt_single_line(&row, "honey_type", &source_location)?;
    let origin_country: Option<SingleLineText> =
        decode_opt_single_line(&row, "origin_country", &source_location)?;
    let origin_region: Option<SingleLineText> =
        decode_opt_single_line(&row, "origin_region", &source_location)?;
    let origin_city: Option<SingleLineText> =
        decode_opt_single_line(&row, "origin_city", &source_location)?;

    let raw_note: Option<String> = row.try_get("note").map_err(CoreError::from_sqlx)?;
    let note: Option<BottleMemoBody> = match raw_note {
        Some(raw) => Some(BottleMemoBody::from_db_str(&raw, &source_location, "note")?),
        None => None,
    };

    let raw_created_at: String = row.try_get("created_at").map_err(CoreError::from_sqlx)?;
    let created_at: JstDateTime =
        JstDateTime::from_db_str(&raw_created_at, &source_location, "created_at")?;

    let raw_updated_at: String = row.try_get("updated_at").map_err(CoreError::from_sqlx)?;
    let updated_at: JstDateTime =
        JstDateTime::from_db_str(&raw_updated_at, &source_location, "updated_at")?;

    HoneyProduct::from_persisted(
        id,
        owner_user_id,
        name_jp,
        name_en,
        beekeeper_id,
        honey_type,
        origin_country,
        origin_region,
        origin_city,
        flower_ids,
        note,
        created_at,
        updated_at,
    )
    .map_err(CoreError::from)
}

fn decode_opt_single_line(
    row: &sqlx::sqlite::SqliteRow,
    col: &str,
    source_location: &str,
) -> Result<Option<SingleLineText>, CoreError> {
    let raw: Option<String> = row.try_get(col).map_err(CoreError::from_sqlx)?;
    match raw {
        Some(val) => Ok(Some(SingleLineText::from_db_str(
            &val,
            source_location,
            col,
        )?)),
        None => Ok(None),
    }
}
