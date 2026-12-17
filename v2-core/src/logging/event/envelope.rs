//! 全イベント共通の封筒型（`EventEnvelope`）。
//!
//! 責務:
//! - 共通ヘッダ（`event_id`, `event_version`, `application_version`, `db_schema_version`,
//!   `timestamp`, `context`）と、`#[serde(flatten)]` によるフラットな `event` + `payload` を合成する。
//! - 1 つの JSON オブジェクトのトップレベルに共通ヘッダ・`event`・`payload` が確実に並ぶことを
//!   シリアライズ／デシリアライズ双方のテストで保証する。

use crate::clock::JstDateTime;
use crate::logging::context::LogContext;
use crate::logging::event::log_event::LogEvent;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// 運用ログ（`application.jsonl`）出力時に値を強制マスクする機密キー名一覧。
const REDACTED_MARKER: &str = "[REDACTED]";
const SENSITIVE_FIELD_KEYS: &[&str] = &[
    "password",
    "password_hash",
    "email_hash",
    "session_token",
    "access_token",
    "refresh_token",
    "authorization",
    "cookie",
    "secret",
];

/// 現行のイベントスキーマバージョン。
pub const CURRENT_EVENT_VERSION: u32 = 1;

/// 現行の HoneyNote v2 DB スキーマバージョン（マイグレーション番号 0002 まで適用済み）。
pub const CURRENT_DB_SCHEMA_VERSION: u32 = 2;

/// 全構造化ログおよび RecoveryJournal レコードの共通エンベロープ（設計仕様 §7.3）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    /// イベント 1 件ごとの一意識別子（UUID v4）。
    pub event_id: Uuid,
    /// イベント形式のバージョン（復旧バッチが未知バージョンを黙って無視しないための識別子）。
    pub event_version: u32,
    /// 出力元アプリケーションのバージョン。
    pub application_version: String,
    /// 出力時点の DB スキーマバージョン。
    pub db_schema_version: u32,
    /// 共通 JST クロック（`+09:00`・ミリ秒精度）で取得した発生時刻。
    pub timestamp: JstDateTime,
    /// 追跡 ID 群を束ねる共通コンテキスト。
    pub context: LogContext,
    /// フラット展開されるイベント種別（`event`）および型付き本体（`payload`）。
    #[serde(flatten)]
    pub body: LogEvent,
}

impl EventEnvelope {
    /// 既定のバージョン情報と新規 UUID v4 の `event_id` で `EventEnvelope` を構築する。
    pub fn new(timestamp: JstDateTime, context: LogContext, body: LogEvent) -> Self {
        Self {
            event_id: Uuid::new_v4(),
            event_version: CURRENT_EVENT_VERSION,
            application_version: env!("CARGO_PKG_VERSION").to_string(),
            db_schema_version: CURRENT_DB_SCHEMA_VERSION,
            timestamp,
            context,
            body,
        }
    }

    /// テストや移行用途向けに、バージョンおよび `event_id` を明示指定して構築する。
    pub fn with_metadata(
        event_id: Uuid,
        event_version: u32,
        application_version: impl Into<String>,
        db_schema_version: u32,
        timestamp: JstDateTime,
        context: LogContext,
        body: LogEvent,
    ) -> Self {
        Self {
            event_id,
            event_version,
            application_version: application_version.into(),
            db_schema_version,
            timestamp,
            context,
            body,
        }
    }

    /// UTF-8 JSON バイト列へシリアライズする。
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// UTF-8 JSON バイト列からデシリアライズする。
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }

    /// 運用ログ（`application.jsonl`）出力向けに、`password_hash` などの機密項目を
    /// 強制的に `"[REDACTED]"` へ上書きした複製を返す。
    ///
    /// - `RecoveryJournal` には DB 復元のための完全データを残しつつ、
    ///   `OperationLogger` への機密流出を構造的に防止する（設計仕様 §10）。
    pub fn redacted_for_operation_log(&self) -> Self {
        let mut cloned: Self = self.clone();
        match &mut cloned.body {
            LogEvent::TransactionPrepared(payload) => {
                for change in &mut payload.changes {
                    redact_json_value(&mut change.record_key);
                    if let Some(ref mut before) = change.before {
                        redact_json_value(before);
                    }
                    if let Some(ref mut after) = change.after {
                        redact_json_value(after);
                    }
                }
            }
            LogEvent::OperationAccepted(payload) => {
                redact_json_value(&mut payload.normalized_command);
            }
            _ => {}
        }
        cloned
    }
}

fn redact_json_value(val: &mut Value) {
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let lower: String = k.to_ascii_lowercase();
                if SENSITIVE_FIELD_KEYS
                    .iter()
                    .any(|sensitive: &&str| lower == *sensitive)
                {
                    *v = Value::String(REDACTED_MARKER.to_string());
                } else {
                    redact_json_value(v);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                redact_json_value(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{EventEnvelope, CURRENT_DB_SCHEMA_VERSION, CURRENT_EVENT_VERSION};
    use crate::clock::JstDateTime;
    use crate::domain::id::{CommitSeq, OperationId, RequestId, TransactionId, UserId};
    use crate::error::{ErrorCode, SqliteErrorCode, TransactionOutcome, TransactionStage};
    use crate::logging::context::LogContext;
    use crate::logging::event::log_event::LogEvent;
    use crate::logging::event::operation_events::{
        OperationAcceptedPayload, OperationCompletedPayload, OperationFailedPayload,
        OperationReplayedPayload, OperationStartedPayload,
    };
    use crate::logging::event::request_events::{RequestReceivedPayload, RequestRejectedPayload};
    use crate::logging::event::transaction_events::{
        TransactionCommitObservedPayload, TransactionCommitUncertainPayload,
        TransactionFailedPayload, TransactionPreparedPayload, TransactionRollbackFailedPayload,
        TransactionRolledBackPayload,
    };
    use crate::persistence::transaction::DbChange;
    use serde_json::{json, Value};

    /// 全 13 種の LogEvent を含む EventEnvelope がトップレベルフラット形式で JSON Round-trip すること
    #[test]
    fn round_trips_all_13_event_variants_in_flat_envelope_format() {
        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 10, 0, 0, 123).unwrap();
        let tx_id: TransactionId = TransactionId::new_v4();
        let commit_seq: CommitSeq = CommitSeq::new(10).unwrap();
        let ctx: LogContext = LogContext::empty()
            .with_http_request_id("http-req-1")
            .with_request_id(RequestId::new_v4())
            .with_operation_id(OperationId::new_v4())
            .with_transaction_id(tx_id)
            .with_commit_seq(commit_seq)
            .with_actor_user_id(UserId::new(1).unwrap());

        let sample_change: DbChange = DbChange::from_buffer_row(
            0,
            "honey_bottles".to_string(),
            "INSERT",
            r#"{"id":101}"#,
            None,
            Some(r#"{"id":101,"serial_number":1}"#),
        )
        .unwrap();

        let all_events: Vec<LogEvent> = vec![
            LogEvent::RequestReceived(RequestReceivedPayload {
                method: "POST".to_string(),
                path: "/api/v2/bottles".to_string(),
                remote_addr: Some("127.0.0.1".to_string()),
            }),
            LogEvent::RequestRejected(RequestRejectedPayload {
                error_code: ErrorCode::DtoValidationError,
                field: Some("quantity".to_string()),
                validation_code: "OUT_OF_RANGE".to_string(),
                reason: "quantity must be >= 1".to_string(),
            }),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
            }),
            LogEvent::OperationAccepted(OperationAcceptedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
                fingerprint_version: Some(1),
                command_fingerprint: Some("abcdef0123456789".to_string()),
                normalized_command: json!({"quantity": 2}),
            }),
            LogEvent::OperationCompleted(OperationCompletedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
                commit_seq: Some(commit_seq),
                outcome: TransactionOutcome::Committed,
                result_ids: vec![101, 102],
            }),
            LogEvent::OperationFailed(OperationFailedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
                error_code: ErrorCode::DbConstraintError,
                outcome: TransactionOutcome::RolledBack,
                reason: "unique constraint violated".to_string(),
            }),
            LogEvent::OperationReplayed(OperationReplayedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
                original_commit_seq: commit_seq,
                result_reference: Some("idempotency_key:1".to_string()),
            }),
            LogEvent::TransactionPrepared(TransactionPreparedPayload {
                transaction_id: tx_id,
                provisional_commit_seq: commit_seq,
                operation_name: "CreateHoneyBottles".to_string(),
                changes: vec![sample_change],
            }),
            LogEvent::TransactionFailed(TransactionFailedPayload {
                transaction_id: tx_id,
                stage: TransactionStage::Begin,
                error_code: ErrorCode::TransactionError,
                outcome: TransactionOutcome::NotStarted,
                sqlite_code: SqliteErrorCode::from_code_str("5"),
                reason: "database is locked".to_string(),
            }),
            LogEvent::TransactionRolledBack(TransactionRolledBackPayload {
                transaction_id: tx_id,
                outcome: TransactionOutcome::RolledBack,
                reason: "journal sync failed".to_string(),
            }),
            LogEvent::TransactionRollbackFailed(TransactionRollbackFailedPayload {
                transaction_id: tx_id,
                outcome: TransactionOutcome::RollbackFailed,
                original_error_code: Some(ErrorCode::JournalError),
                original_error: Some("disk full".to_string()),
                rollback_sqlite_code: SqliteErrorCode::from_code_str("5"),
                rollback_error: "busy during rollback".to_string(),
            }),
            LogEvent::TransactionCommitUncertain(TransactionCommitUncertainPayload {
                transaction_id: tx_id,
                provisional_commit_seq: commit_seq,
                outcome: TransactionOutcome::Unknown,
                sqlite_code: None,
                reason: "connection lost during commit".to_string(),
            }),
            LogEvent::TransactionCommitObserved(TransactionCommitObservedPayload {
                transaction_id: tx_id,
                commit_seq,
                outcome: TransactionOutcome::Committed,
                change_count: 1,
            }),
        ];

        assert_eq!(all_events.len(), 13);

        for body in all_events {
            let expected_name: &str = body.event_name();
            let env: EventEnvelope = EventEnvelope::new(ts, ctx.clone(), body);
            assert_eq!(env.event_version, CURRENT_EVENT_VERSION);
            assert_eq!(env.db_schema_version, CURRENT_DB_SCHEMA_VERSION);

            let bytes: Vec<u8> = env.to_json_bytes().expect("serialize envelope");
            let raw_val: Value = serde_json::from_slice(&bytes).expect("parse raw json");
            let obj: &serde_json::Map<String, Value> =
                raw_val.as_object().expect("envelope must be JSON object");

            // トップレベルに共通ヘッダ + event + payload がフラット展開されていることを検証する。
            assert!(obj.contains_key("event_id"));
            assert!(obj.contains_key("event_version"));
            assert!(obj.contains_key("application_version"));
            assert!(obj.contains_key("db_schema_version"));
            assert!(obj.contains_key("timestamp"));
            assert!(obj.contains_key("context"));
            assert_eq!(obj.get("event").and_then(Value::as_str), Some(expected_name));
            assert!(obj.get("payload").is_some());
            assert!(!obj.contains_key("body"));

            let decoded: EventEnvelope =
                EventEnvelope::from_json_bytes(&bytes).expect("deserialize envelope");
            assert_eq!(decoded, env);
        }
    }

    /// RecoveryJournal 必須同期対象イベント 4 種と非対象イベントが正しく判定されること
    #[test]
    fn distinguishes_recovery_journal_events_from_operational_only_events() {
        let tx_id: TransactionId = TransactionId::new_v4();
        let seq: CommitSeq = CommitSeq::new(1).unwrap();

        assert!(LogEvent::OperationAccepted(OperationAcceptedPayload {
            operation_name: "op".to_string(),
            fingerprint_version: None,
            command_fingerprint: None,
            normalized_command: json!({}),
        })
        .requires_recovery_journal());
        assert!(LogEvent::TransactionPrepared(TransactionPreparedPayload {
            transaction_id: tx_id,
            provisional_commit_seq: seq,
            operation_name: "op".to_string(),
            changes: vec![],
        })
        .requires_recovery_journal());
        assert!(
            LogEvent::TransactionCommitObserved(TransactionCommitObservedPayload {
                transaction_id: tx_id,
                commit_seq: seq,
                outcome: TransactionOutcome::Committed,
                change_count: 0,
            })
            .requires_recovery_journal()
        );
        assert!(
            LogEvent::TransactionCommitUncertain(TransactionCommitUncertainPayload {
                transaction_id: tx_id,
                provisional_commit_seq: seq,
                outcome: TransactionOutcome::Unknown,
                sqlite_code: None,
                reason: "uncertain".to_string(),
            })
            .requires_recovery_journal()
        );
        assert!(!LogEvent::RequestReceived(RequestReceivedPayload {
            method: "GET".to_string(),
            path: "/".to_string(),
            remote_addr: None,
        })
        .requires_recovery_journal());
    }
}
