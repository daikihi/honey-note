//! 構造化ログおよび RecoveryJournal 境界モジュール（`logging`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod context;
pub mod event;
pub mod journal;
pub mod operation_logger;

pub use context::LogContext;
pub use event::{
    EventEnvelope, LogEvent, OperationAcceptedPayload, OperationCompletedPayload,
    OperationFailedPayload, OperationReplayedPayload, OperationStartedPayload,
    RequestReceivedPayload, RequestRejectedPayload, TransactionCommitObservedPayload,
    TransactionCommitUncertainPayload, TransactionFailedPayload, TransactionPreparedPayload,
    TransactionRollbackFailedPayload, TransactionRolledBackPayload, CURRENT_DB_SCHEMA_VERSION,
    CURRENT_EVENT_VERSION,
};
pub use operation_logger::{FileOperationLogger, InMemoryOperationLogger, OperationLogger};
