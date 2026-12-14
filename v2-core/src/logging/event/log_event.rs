//! 型付き構造化ログイベント本体（`LogEvent`、全 13 種）。
//!
//! 責務:
//! - 設計仕様 §7.4 で必須定義された 13 種のイベントを、`event` タグと必須の `payload`
//!   を持つ隣接タグ形式（`#[serde(tag = "event", content = "payload")]`）で型安全に表現する。

use crate::logging::event::operation_events::{
    OperationAcceptedPayload, OperationCompletedPayload, OperationFailedPayload,
    OperationReplayedPayload, OperationStartedPayload,
};
use crate::logging::event::request_events::{RequestReceivedPayload, RequestRejectedPayload};
use crate::logging::event::transaction_events::{
    TransactionCommitObservedPayload, TransactionCommitUncertainPayload, TransactionFailedPayload,
    TransactionPreparedPayload, TransactionRollbackFailedPayload, TransactionRolledBackPayload,
};
use serde::{Deserialize, Serialize};

/// HoneyNote v2 の全構造化イベントを表すタグ付き enum（設計仕様 §7.3 / §7.4）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload")]
pub enum LogEvent {
    #[serde(rename = "request.received")]
    RequestReceived(RequestReceivedPayload),
    #[serde(rename = "request.rejected")]
    RequestRejected(RequestRejectedPayload),
    #[serde(rename = "operation.started")]
    OperationStarted(OperationStartedPayload),
    #[serde(rename = "operation.accepted")]
    OperationAccepted(OperationAcceptedPayload),
    #[serde(rename = "operation.completed")]
    OperationCompleted(OperationCompletedPayload),
    #[serde(rename = "operation.failed")]
    OperationFailed(OperationFailedPayload),
    #[serde(rename = "operation.replayed")]
    OperationReplayed(OperationReplayedPayload),
    #[serde(rename = "transaction.prepared")]
    TransactionPrepared(TransactionPreparedPayload),
    #[serde(rename = "transaction.failed")]
    TransactionFailed(TransactionFailedPayload),
    #[serde(rename = "transaction.rolled_back")]
    TransactionRolledBack(TransactionRolledBackPayload),
    #[serde(rename = "transaction.rollback_failed")]
    TransactionRollbackFailed(TransactionRollbackFailedPayload),
    #[serde(rename = "transaction.commit_uncertain")]
    TransactionCommitUncertain(TransactionCommitUncertainPayload),
    #[serde(rename = "transaction.commit_observed")]
    TransactionCommitObserved(TransactionCommitObservedPayload),
}

impl LogEvent {
    /// イベント種別の安定した文字列表現を返す。
    pub const fn event_name(&self) -> &'static str {
        match self {
            Self::RequestReceived(_) => "request.received",
            Self::RequestRejected(_) => "request.rejected",
            Self::OperationStarted(_) => "operation.started",
            Self::OperationAccepted(_) => "operation.accepted",
            Self::OperationCompleted(_) => "operation.completed",
            Self::OperationFailed(_) => "operation.failed",
            Self::OperationReplayed(_) => "operation.replayed",
            Self::TransactionPrepared(_) => "transaction.prepared",
            Self::TransactionFailed(_) => "transaction.failed",
            Self::TransactionRolledBack(_) => "transaction.rolled_back",
            Self::TransactionRollbackFailed(_) => "transaction.rollback_failed",
            Self::TransactionCommitUncertain(_) => "transaction.commit_uncertain",
            Self::TransactionCommitObserved(_) => "transaction.commit_observed",
        }
    }

    /// `RecoveryJournal` への耐久同期（`append_and_sync`）対象イベントかどうかを返す。
    pub const fn requires_recovery_journal(&self) -> bool {
        matches!(
            self,
            Self::OperationAccepted(_)
                | Self::TransactionPrepared(_)
                | Self::TransactionCommitObserved(_)
                | Self::TransactionCommitUncertain(_)
        )
    }
}
