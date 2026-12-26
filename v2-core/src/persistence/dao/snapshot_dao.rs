//! `honey_bottle_product_snapshots` および `honey_bottle_flowers` テーブル向け DAO。
//!
//! 責務:
//! - ボトル 1:1 スナップショットおよびボトル独立の蜜源花関連の INSERT / SELECT を行う。
//! - `INSERT OR REPLACE` は一切使用しない。

use crate::clock::JstDateTime;
use crate::domain::entity::HoneyBottleProductSnapshot;
use crate::domain::id::{FlowerId, HoneyBottleId};
use crate::domain::values::{
    BottleMemoBody, HarvestYear, HoneyProductName, PositiveGrams, SingleLineText, VariantLabel,
};
use crate::error::CoreError;
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// `honey_bottle_product_snapshots` および `honey_bottle_flowers` へ 1 本分のスナップショットを挿入する。
pub async fn insert_product_snapshot(
    conn: &mut SqliteConnection,
    snapshot: &HoneyBottleProductSnapshot,
) -> Result<(), CoreError> {
    let updated_str: String = snapshot.updated_at().to_rfc3339_millis();

    sqlx::query(
        "INSERT INTO honey_bottle_product_snapshots \
         (honey_bottle_id, name_jp, name_en, beekeeper_name_jp, beekeeper_name_en, \
          honey_type, origin_country, origin_region, origin_city, variant_label, \
          harvest_year, volume_grams, product_note, variant_note, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(snapshot.honey_bottle_id().as_i64())
    .bind(snapshot.name_jp().as_str())
    .bind(snapshot.name_en().map(HoneyProductName::as_str))
    .bind(snapshot.beekeeper_name_jp().map(HoneyProductName::as_str))
    .bind(snapshot.beekeeper_name_en().map(HoneyProductName::as_str))
    .bind(snapshot.honey_type().map(SingleLineText::as_str))
    .bind(snapshot.origin_country().map(SingleLineText::as_str))
    .bind(snapshot.origin_region().map(SingleLineText::as_str))
    .bind(snapshot.origin_city().map(SingleLineText::as_str))
    .bind(snapshot.variant_label().map(VariantLabel::as_str))
    .bind(snapshot.harvest_year().map(|year| i64::from(year.as_u16())))
    .bind(
        snapshot
            .volume_grams()
            .map(|grams| i64::from(grams.as_u32())),
    )
    .bind(snapshot.product_note().map(BottleMemoBody::as_str))
    .bind(snapshot.variant_note().map(BottleMemoBody::as_str))
    .bind(&updated_str)
    .execute(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    let mut sorted_flower_ids: Vec<FlowerId> = snapshot.flower_ids().to_vec();
    sorted_flower_ids.sort_by_key(|id: &FlowerId| id.as_i64());
    sorted_flower_ids.dedup();

    for flower_id in sorted_flower_ids {
        sqlx::query(
            "INSERT INTO honey_bottle_flowers (honey_bottle_id, flower_id) VALUES (?, ?)",
        )
        .bind(snapshot.honey_bottle_id().as_i64())
        .bind(flower_id.as_i64())
        .execute(&mut *conn)
        .await
        .map_err(CoreError::from_sqlx)?;
    }

    Ok(())
}

/// ボトル ID に対応するスナップショットおよび `honey_bottle_flowers` を取得する。
pub async fn find_product_snapshot_by_bottle_id(
    conn: &mut SqliteConnection,
    bottle_id: HoneyBottleId,
) -> Result<Option<HoneyBottleProductSnapshot>, CoreError> {
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT honey_bottle_id, name_jp, name_en, beekeeper_name_jp, beekeeper_name_en, \
                honey_type, origin_country, origin_region, origin_city, variant_label, \
                harvest_year, volume_grams, product_note, variant_note, updated_at \
         FROM honey_bottle_product_snapshots \
         WHERE honey_bottle_id = ?",
    )
    .bind(bottle_id.as_i64())
    .fetch_optional(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    let Some(row) = maybe_row else {
        return Ok(None);
    };

    let flower_ids: Vec<FlowerId> = list_bottle_flower_ids(&mut *conn, bottle_id).await?;
    decode_snapshot_row(row, flower_ids).map(Some)
}

/// `honey_bottle_flowers` から指定ボトルに紐づく花 ID を昇順で取得する。
pub async fn list_bottle_flower_ids<'e, E>(
    executor: E,
    bottle_id: HoneyBottleId,
) -> Result<Vec<FlowerId>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows: Vec<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT flower_id FROM honey_bottle_flowers WHERE honey_bottle_id = ? ORDER BY flower_id ASC",
    )
    .bind(bottle_id.as_i64())
    .fetch_all(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    let source_location: String = format!(
        "honey_bottle_flowers(honey_bottle_id={})",
        bottle_id.as_i64()
    );
    let mut ids: Vec<FlowerId> = Vec::with_capacity(rows.len());
    for row in rows {
        let raw_flower_id: i64 = row.try_get("flower_id").map_err(CoreError::from_sqlx)?;
        let flower_id: FlowerId =
            FlowerId::from_db_i64(raw_flower_id, &source_location, "flower_id")?;
        ids.push(flower_id);
    }
    Ok(ids)
}

fn decode_snapshot_row(
    row: sqlx::sqlite::SqliteRow,
    flower_ids: Vec<FlowerId>,
) -> Result<HoneyBottleProductSnapshot, CoreError> {
    let raw_id: i64 = row
        .try_get("honey_bottle_id")
        .map_err(CoreError::from_sqlx)?;
    let source_location: String = format!("honey_bottle_product_snapshots(honey_bottle_id={raw_id})");
    let honey_bottle_id: HoneyBottleId =
        HoneyBottleId::from_db_i64(raw_id, &source_location, "honey_bottle_id")?;

    let raw_name_jp: String = row.try_get("name_jp").map_err(CoreError::from_sqlx)?;
    let name_jp: HoneyProductName =
        HoneyProductName::from_db_str(&raw_name_jp, &source_location, "name_jp")?;

    let name_en: Option<HoneyProductName> =
        decode_opt_product_name(&row, "name_en", &source_location)?;
    let beekeeper_name_jp: Option<HoneyProductName> =
        decode_opt_product_name(&row, "beekeeper_name_jp", &source_location)?;
    let beekeeper_name_en: Option<HoneyProductName> =
        decode_opt_product_name(&row, "beekeeper_name_en", &source_location)?;

    let honey_type: Option<SingleLineText> =
        decode_opt_single_line(&row, "honey_type", &source_location)?;
    let origin_country: Option<SingleLineText> =
        decode_opt_single_line(&row, "origin_country", &source_location)?;
    let origin_region: Option<SingleLineText> =
        decode_opt_single_line(&row, "origin_region", &source_location)?;
    let origin_city: Option<SingleLineText> =
        decode_opt_single_line(&row, "origin_city", &source_location)?;

    let raw_variant_label: Option<String> =
        row.try_get("variant_label").map_err(CoreError::from_sqlx)?;
    let variant_label: Option<VariantLabel> = match raw_variant_label {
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

    let raw_product_note: Option<String> =
        row.try_get("product_note").map_err(CoreError::from_sqlx)?;
    let product_note: Option<BottleMemoBody> = match raw_product_note {
        Some(raw) => Some(BottleMemoBody::from_db_str(
            &raw,
            &source_location,
            "product_note",
        )?),
        None => None,
    };

    let raw_variant_note: Option<String> =
        row.try_get("variant_note").map_err(CoreError::from_sqlx)?;
    let variant_note: Option<BottleMemoBody> = match raw_variant_note {
        Some(raw) => Some(BottleMemoBody::from_db_str(
            &raw,
            &source_location,
            "variant_note",
        )?),
        None => None,
    };

    let raw_updated_at: String = row.try_get("updated_at").map_err(CoreError::from_sqlx)?;
    let updated_at: JstDateTime =
        JstDateTime::from_db_str(&raw_updated_at, &source_location, "updated_at")?;

    Ok(HoneyBottleProductSnapshot::new(
        honey_bottle_id,
        name_jp,
        name_en,
        beekeeper_name_jp,
        beekeeper_name_en,
        honey_type,
        origin_country,
        origin_region,
        origin_city,
        flower_ids,
        variant_label,
        harvest_year,
        volume_grams,
        product_note,
        variant_note,
        updated_at,
    ))
}

fn decode_opt_product_name(
    row: &sqlx::sqlite::SqliteRow,
    col: &str,
    source_location: &str,
) -> Result<Option<HoneyProductName>, CoreError> {
    let raw: Option<String> = row.try_get(col).map_err(CoreError::from_sqlx)?;
    match raw {
        Some(val) => Ok(Some(HoneyProductName::from_db_str(
            &val,
            source_location,
            col,
        )?)),
        None => Ok(None),
    }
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
