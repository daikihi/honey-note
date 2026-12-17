//! DB トランザクション境界イベントの Payload 定義。
//!
//! 対象イベント:
//! - `transaction.prepared`（COMMIT 直前に RecoveryJournal へ必ず耐久同期する完全変更セット）
//! - `transaction.failed`
//! - `transaction.rolled_back`
//! - `transaction.rollback_failed`（元エラーと Rollback エラーの両方を保持）
//! - `transaction.commit_uncertain`（COMMIT 成否不明時の照合用記録）
//! - `transaction.commit_observed`（COMMIT 成功確認後の耐久記録）

use crate::domain::id::{CommitSeq, TransactionId};
use crate::error::{ErrorCode, SqliteErrorCode, TransactionOutcome, TransactionStage};
use crate::persistence::transaction::DbChange;
use serde::{Deserialize, Serialize};

/// `transaction.prepared` イベントの Payload（COMMIT 前に RecoveryJournal へ耐久同期）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionPreparedPayload {
    /// 書き込みトランザクション試行 ID。
    pub transaction_id: TransactionId,
    /// 同一トランザクション内で仮割当された論理クロック（この時点では未 COMMIT）。
    pub provisional_commit_seq: CommitSeq,
    /// 実行中の業務操作名。
    pub operation_name: String,
    /// 監査トリガーで収集した行単位の変更前後全量（`change_index` 昇順）。
    pub changes: Vec<DbChange>,
}

/// `transaction.failed` イベントの Payload（トランザクション内のエラー発生記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionFailedPayload {
    /// 対象トランザクション ID。
    pub transaction_id: TransactionId,
    /// 失敗が発生したトランザクション段階。
    pub stage: TransactionStage,
    /// 失敗原因の共通エラー分類。
    pub error_code: ErrorCode,
    /// エラー発生時点のトランザクション最終観測結果。
    pub outcome: TransactionOutcome,
    /// SQLite の数値エラーコード（DB 由来の場合のみ）。
    pub sqlite_code: Option<SqliteErrorCode>,
    /// 失敗の詳細説明。
    pub reason: String,
}

/// `transaction.rolled_back` イベントの Payload（明示的 Rollback 成功記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionRolledBackPayload {
    /// Rollback されたトランザクション ID。
    pub transaction_id: TransactionId,
    /// トランザクション最終観測結果（`TransactionOutcome::RolledBack`）。
    pub outcome: TransactionOutcome,
    /// Rollback に至った理由。
    pub reason: String,
}

/// `transaction.rollback_failed` イベントの Payload（元エラー有無＋Rollback エラーを保持）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionRollbackFailedPayload {
    /// 対象トランザクション ID。
    pub transaction_id: TransactionId,
    /// トランザクション最終観測結果（`TransactionOutcome::RollbackFailed`）。
    pub outcome: TransactionOutcome,
    /// Rollback を引き起こした元エラーの分類（先行エラーがない `NoChange` クリーンアップ時は `None`）。
    pub original_error_code: Option<ErrorCode>,
    /// 元エラーの詳細メッセージ（先行エラーがない場合は `None`）。
    pub original_error: Option<String>,
    /// Rollback 実行時の SQLite 数値エラーコード（取得できた場合のみ）。
    pub rollback_sqlite_code: Option<SqliteErrorCode>,
    /// Rollback 失敗時の詳細メッセージ。
    pub rollback_error: String,
}

/// `transaction.commit_uncertain` イベントの Payload（COMMIT 成否不明時の照合記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionCommitUncertainPayload {
    /// 照合対象のトランザクション ID。
    pub transaction_id: TransactionId,
    /// 仮割当されていた論理クロック（DB 側 `db_transactions` との照合キー）。
    pub provisional_commit_seq: CommitSeq,
    /// トランザクション最終観測結果（`TransactionOutcome::Unknown`）。
    pub outcome: TransactionOutcome,
    /// SQLite の数値エラーコード（取得できた場合のみ）。
    pub sqlite_code: Option<SqliteErrorCode>,
    /// 成否不明となった理由。
    pub reason: String,
}

/// `transaction.commit_observed` イベントの Payload（SQLite COMMIT 成功確認後の記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionCommitObservedPayload {
    /// 確定したトランザクション ID。
    pub transaction_id: TransactionId,
    /// 確定した論理クロック。
    pub commit_seq: CommitSeq,
    /// トランザクション最終観測結果（`TransactionOutcome::Committed`）。
    pub outcome: TransactionOutcome,
    /// 同一トランザクションに含まれた行変更件数。
    pub change_count: usize,
}
