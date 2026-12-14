//! 型付き構造化イベントモジュール（`logging::event`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod envelope;
pub mod log_event;
pub mod operation_events;
pub mod request_events;
pub mod transaction_events;

pub use envelope::{EventEnvelope, CURRENT_DB_SCHEMA_VERSION, CURRENT_EVENT_VERSION};
pub use log_event::LogEvent;
pub use operation_events::{
    OperationAcceptedPayload, OperationCompletedPayload, OperationFailedPayload,
    OperationReplayedPayload, OperationStartedPayload,
};
pub use request_events::{RequestReceivedPayload, RequestRejectedPayload};
pub use transaction_events::{
    TransactionCommitObservedPayload, TransactionCommitUncertainPayload, TransactionFailedPayload,
    TransactionPreparedPayload, TransactionRollbackFailedPayload, TransactionRolledBackPayload,
};
