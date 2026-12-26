//! `idempotency_keys` テーブル向け DAO。
//!
//! 責務:
//! - `(owner_user_id, request_id)` を主キーとする成功済み冪等性記録の検索・挿入を行う。
//! - `INSERT OR REPLACE` は一切使用しない。

use crate::clock::JstDateTime;
use crate::domain::command::CommandFingerprint;
use crate::domain::id::{CommitSeq, RequestId, UserId};
use crate::error::{CoreError, DataIntegrityError};
use sqlx::{Executor, Row, Sqlite, SqliteConnection};

/// `idempotency_keys` テーブルから復元された成功済み冪等性レコード。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedIdempotencyKey {
    pub owner_user_id: UserId,
    pub request_id: RequestId,
    pub operation_name: String,
    pub fingerprint_version: u32,
    pub command_fingerprint: CommandFingerprint,
    pub response_json: String,
    pub commit_seq: CommitSeq,
    pub created_at: JstDateTime,
}

/// `(owner_user_id, request_id)` で成功済み冪等性記録を 1 件取得する。
pub async fn find_idempotency_key<'e, E>(
    executor: E,
    owner_user_id: UserId,
    request_id: RequestId,
) -> Result<Option<PersistedIdempotencyKey>, CoreError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let req_id_str: String = request_id.to_hyphenated_lower();
    let maybe_row: Option<sqlx::sqlite::SqliteRow> = sqlx::query(
        "SELECT owner_user_id, request_id, operation_name, fingerprint_version, \
                command_fingerprint, response_json, commit_seq, created_at \
         FROM idempotency_keys \
         WHERE owner_user_id = ? AND request_id = ?",
    )
    .bind(owner_user_id.as_i64())
    .bind(&req_id_str)
    .fetch_optional(executor)
    .await
    .map_err(CoreError::from_sqlx)?;

    maybe_row.map(decode_idempotency_row).transpose()
}

/// 成功済み冪等性記録を `idempotency_keys` へ 1 行挿入する。
pub async fn insert_idempotency_key(
    conn: &mut SqliteConnection,
    record: &PersistedIdempotencyKey,
) -> Result<(), CoreError> {
    let req_id_str: String = record.request_id.to_hyphenated_lower();
    let commit_seq_i64: i64 = record.commit_seq.to_db_i64()?;
    let created_at_str: String = record.created_at.to_rfc3339_millis();

    sqlx::query(
        "INSERT INTO idempotency_keys \
         (owner_user_id, request_id, operation_name, fingerprint_version, \
          command_fingerprint, response_json, commit_seq, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(record.owner_user_id.as_i64())
    .bind(&req_id_str)
    .bind(&record.operation_name)
    .bind(i64::from(record.fingerprint_version))
    .bind(record.command_fingerprint.as_str())
    .bind(&record.response_json)
    .bind(commit_seq_i64)
    .bind(&created_at_str)
    .execute(&mut *conn)
    .await
    .map_err(CoreError::from_sqlx)?;

    Ok(())
}

fn decode_idempotency_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<PersistedIdempotencyKey, CoreError> {
    let raw_owner: i64 = row.try_get("owner_user_id").map_err(CoreError::from_sqlx)?;
    let raw_req_id: String = row.try_get("request_id").map_err(CoreError::from_sqlx)?;
    let source_location: String =
        format!("idempotency_keys(owner_user_id={raw_owner}, request_id={raw_req_id})");

    let owner_user_id: UserId = UserId::from_db_i64(raw_owner, &source_location, "owner_user_id")?;
    let request_id: RequestId =
        RequestId::from_db_str(&raw_req_id, &source_location, "request_id")?;

    let operation_name: String = row
        .try_get("operation_name")
        .map_err(CoreError::from_sqlx)?;
    if operation_name.is_empty() {
        return Err(DataIntegrityError::new(
            &source_location,
            "operation_name",
            "persisted operation_name must not be empty",
        )
        .into());
    }

    let raw_fp_ver: i64 = row
        .try_get("fingerprint_version")
        .map_err(CoreError::from_sqlx)?;
    let fingerprint_version: u32 = u32::try_from(raw_fp_ver)
        .ok()
        .filter(|ver: &u32| *ver >= 1)
        .ok_or_else(|| {
            DataIntegrityError::new(
                &source_location,
                "fingerprint_version",
                format!("persisted fingerprint_version must be >= 1, got {raw_fp_ver}"),
            )
        })?;

    let raw_fp: String = row
        .try_get("command_fingerprint")
        .map_err(CoreError::from_sqlx)?;
    let command_fingerprint: CommandFingerprint =
        CommandFingerprint::from_db_str(&raw_fp, &source_location, "command_fingerprint")?;

    let response_json: String = row
        .try_get("response_json")
        .map_err(CoreError::from_sqlx)?;
    if response_json.is_empty() {
        return Err(DataIntegrityError::new(
            &source_location,
            "response_json",
            "persisted response_json must not be empty",
        )
        .into());
    }

    let raw_commit_seq: i64 = row.try_get("commit_seq").map_err(CoreError::from_sqlx)?;
    let commit_seq: CommitSeq =
        CommitSeq::from_db_i64(raw_commit_seq, &source_location, "commit_seq")?;

    let raw_created_at: String = row.try_get("created_at").map_err(CoreError::from_sqlx)?;
    let created_at: JstDateTime =
        JstDateTime::from_db_str(&raw_created_at, &source_location, "created_at")?;

    Ok(PersistedIdempotencyKey {
        owner_user_id,
        request_id,
        operation_name,
        fingerprint_version,
        command_fingerprint,
        response_json,
        commit_seq,
        created_at,
    })
}
