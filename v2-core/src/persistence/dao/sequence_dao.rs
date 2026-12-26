//! `user_bottle_sequences` テーブル向け DAO。
//!
//! 責務・不変条件:
//! - ユーザー内ボトル連番の高水位（`last_serial`）を取得・更新する。
//! - `guard_honey_bottles_no_serial_reuse` トリガーの仕様に従い、
//!   `BEGIN IMMEDIATE` 内で「現在高水位を取得 → 新規ボトルを挿入 → 高水位を前進更新」の順で使用する。
//! - `INSERT OR REPLACE` は絶対に使用せず、`INSERT ... ON CONFLICT(user_id) DO UPDATE` を使用する
//!   （`guard_user_bottle_sequences_no_delete` および監査トリガーの整合維持）。

use crate::clock::JstDateTime;
use crate::domain::id::UserId;
use crate::domain::values::SerialNumber;
use crate::error::{CoreError, DataIntegrityError};
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// 指定ユーザーの現在の連番高水位（行未作成時は `0`）を返す。
pub async fn find_last_serial<'e, E>(executor: E, user_id: UserId) -> Result<u64, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let maybe_row: Option<sqlx::sqlite::SqliteRow> =
        sqlx::query("SELECT last_serial FROM user_bottle_sequences WHERE user_id = ?")
            .bind(user_id.as_i64())
            .fetch_optional(executor)
            .await
            .map_err(CoreError::from_sqlx)?;

    let Some(row) = maybe_row else {
        return Ok(0);
    };

    let raw_last: i64 = row.try_get("last_serial").map_err(CoreError::from_sqlx)?;
    if raw_last < 0 {
        return Err(DataIntegrityError::new(
            format!("user_bottle_sequences(user_id={})", user_id.as_i64()),
            "last_serial",
            format!("persisted last_serial must be >= 0, got {raw_last}"),
        )
        .into());
    }
    Ok(raw_last as u64)
}

/// 指定ユーザーの連番高水位を新しい `last_serial` へ前進更新する（`INSERT ... ON CONFLICT DO UPDATE`）。
pub async fn advance_last_serial(
    conn: &mut SqliteConnection,
    user_id: UserId,
    new_last_serial: SerialNumber,
    now: JstDateTime,
) -> Result<(), CoreError> {
    let last_i64: i64 = new_last_serial.to_db_i64()?;
    let now_str: String = now.to_rfc3339_millis();

    sqlx::query(
        "INSERT INTO user_bottle_sequences (user_id, last_serial, updated_at) \
         VALUES (?, ?, ?) \
         ON CONFLICT(user_id) DO UPDATE SET \
             last_serial = excluded.last_serial, \
             updated_at = excluded.updated_at",
    )
    .bind(user_id.as_i64())
    .bind(last_i64)
    .bind(&now_str)
    .execute(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    Ok(())
}
