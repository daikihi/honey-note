//! `honey_product_variants` テーブル向け DAO。
//!
//! 責務:
//! - バリエーションマスターの INSERT / SELECT および厳格な DB 復元検証を行う。
//! - `INSERT OR REPLACE` は一切使用しない。

use crate::clock::JstDateTime;
use crate::domain::command::CreateVariantCommand;
use crate::domain::entity::HoneyProductVariant;
use crate::domain::id::{ProductId, UserId, VariantId};
use crate::domain::values::{BottleMemoBody, HarvestYear, PositiveGrams, VariantLabel};
use crate::error::CoreError;
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// `honey_product_variants` へ新規バリエーションを挿入し、採番された `VariantId` を返す。
pub async fn insert_variant(
    conn: &mut SqliteConnection,
    owner_user_id: UserId,
    cmd: &CreateVariantCommand,
    now: JstDateTime,
) -> Result<VariantId, CoreError> {
    let now_str: String = now.to_rfc3339_millis();
    let raw_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants \
         (owner_user_id, product_id, variant_label, harvest_year, volume_grams, note, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
         RETURNING id",
    )
    .bind(owner_user_id.as_i64())
    .bind(cmd.product_id().as_i64())
    .bind(cmd.variant_label().map(VariantLabel::as_str))
    .bind(cmd.harvest_year().map(|year| i64::from(year.as_u16())))
    .bind(cmd.volume_grams().map(|grams| i64::from(grams.as_u32())))
    .bind(cmd.note().map(BottleMemoBody::as_str))
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    VariantId::from_db_i64(raw_id, "honey_product_variants", "id").map_err(CoreError::from)
}

/// 主キー `id` で `honey_product_variants` を 1 件取得する（所有者フィルタなし）。
pub async fn find_variant_by_id<'e, E>(
    executor: E,
    variant_id: VariantId,
) -> Result<Option<HoneyProductVariant>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, product_id, variant_label, harvest_year, \
                volume_grams, note, created_at, updated_at \
         FROM honey_product_variants \
         WHERE id = ?",
    )
    .bind(variant_id.as_i64())
    .fetch_optional(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    maybe_row.map(decode_variant_row).transpose()
}

/// 商品 ID に紐づく `honey_product_variants` 一覧を `id ASC` で取得する。
pub async fn list_variants_by_product<'e, E>(
    executor: E,
    product_id: ProductId,
) -> Result<Vec<HoneyProductVariant>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows: Vec<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT id, owner_user_id, product_id, variant_label, harvest_year, \
                volume_grams, note, created_at, updated_at \
         FROM honey_product_variants \
         WHERE product_id = ? \
         ORDER BY id ASC",
    )
    .bind(product_id.as_i64())
    .fetch_all(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    rows.into_iter().map(decode_variant_row).collect()
}

fn decode_variant_row(row: sqlx::sqlite::SqliteRow) -> Result<HoneyProductVariant, CoreError> {
    let raw_id: i64 = row.try_get("id").map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("honey_product_variants(id={raw_id})");
    let id: VariantId = VariantId::from_db_i64(raw_id, &source_location, "id")?;

    let raw_owner: i64 = row.try_get("owner_user_id").map_err(CoreError::from_sqlx)?;
    let owner_user_id: UserId = UserId::from_db_i64(raw_owner, &source_location, "owner_user_id")?;

    let raw_product_id: i64 = row.try_get("product_id").map_err(CoreError::from_sqlx)?;
    let product_id: ProductId =
        ProductId::from_db_i64(raw_product_id, &source_location, "product_id")?;

    let raw_label: Option<String> = row.try_get("variant_label").map_err(CoreError::from_sqlx)?;
    let variant_label: Option<VariantLabel> = match raw_label {
        Some(raw) => Some(VariantLabel::from_db_str(
            &raw,
            &source_location,
            "variant_label",
        )?),
        None => None,
    };

    let raw_harvest_year: Option<i64> =
        row.try_get("harvest_year").map_err(CoreError::from_sqlx)?;
    let harvest_year: Option<HarvestYear> = match raw_harvest_year {
        Some(raw) => Some(HarvestYear::from_db_i64(
            raw,
            &source_location,
            "harvest_year",
        )?),
        None => None,
    };

    let raw_volume_grams: Option<i64> =
        row.try_get("volume_grams").map_err(CoreError::from_sqlx)?;
    let volume_grams: Option<PositiveGrams> = match raw_volume_grams {
        Some(raw) => Some(PositiveGrams::from_db_i64(
            raw,
            &source_location,
            "volume_grams",
        )?),
        None => None,
    };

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

    HoneyProductVariant::from_persisted(
        id,
        owner_user_id,
        product_id,
        variant_label,
        harvest_year,
        volume_grams,
        note,
        created_at,
        updated_at,
    )
    .map_err(CoreError::from)
}
