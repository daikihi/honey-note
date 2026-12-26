//! UseCase 共通のエラー結果・監査ログ補助関数。
//!
//! 責務:
//! - `operation.failed` の `reason` へ生入力値や DB 内部制約名を漏らさず、
//!   安全な固定理由コード・分類文字列のみを抽出する。
//! - `CoreError` から対応する `TransactionOutcome` を一貫して導出する。

use crate::error::{CoreError, TransactionOutcome};
use crate::logging::{LogContext, LogEvent, OperationFailedPayload};
use crate::persistence::TransactionManager;

/// `CoreError` に対する安全な監査ログ理由文字列を返す（機密値・生入力を含めない）。
pub fn safe_operation_failure_reason(err: &CoreError) -> String {
    match err {
        CoreError::Authorization(auth) => auth.code.clone(),
        CoreError::NotFound(nf) => format!("RESOURCE_NOT_FOUND:{}", nf.resource),
        CoreError::Conflict(conflict) => conflict.code.clone(),
        CoreError::DomainValidation(dv) => format!("DOMAIN_VALIDATION:{}", dv.code),
        CoreError::DaoConversion(conv) => format!("DAO_CONVERSION:{}", conv.field),
        CoreError::DbConstraint(db) => format!("DB_CONSTRAINT:{:?}", db.kind),
        CoreError::DbOperation(db) => {
            if db.is_busy {
                "DB_OPERATION:SQLITE_BUSY".to_string()
            } else {
                "DB_OPERATION_FAILED".to_string()
            }
        }
        CoreError::DbRead(db) => format!("DB_READ:{:?}", db.kind),
        CoreError::DataIntegrity(di) => format!("DATA_INTEGRITY:{}:{}", di.source_location, di.field),
        CoreError::Journal(j) => format!("JOURNAL_ERROR:{:?}", j.kind),
        CoreError::Transaction(tx) => format!("TRANSACTION_ERROR:{:?}", tx.outcome()),
    }
}

/// `CoreError` に対応する `TransactionOutcome` を返す。
pub fn transaction_outcome_for_error(err: &CoreError, tx_started: bool) -> TransactionOutcome {
    match err {
        CoreError::Transaction(tx) => tx.outcome(),
        _ if tx_started => TransactionOutcome::RolledBack,
        _ => TransactionOutcome::NotStarted,
    }
}

/// 業務操作の失敗を `operation.failed` イベントとして `OperationLogger` へ記録する。
pub fn record_operation_failed(
    tx_manager: &TransactionManager,
    context: &LogContext,
    operation_name: &str,
    err: &CoreError,
    tx_started: bool,
) {
    let outcome: TransactionOutcome = transaction_outcome_for_error(err, tx_started);
    let reason: String = safe_operation_failure_reason(err);
    tx_manager.record_operational_event(
        context,
        LogEvent::OperationFailed(OperationFailedPayload {
            operation_name: operation_name.to_string(),
            error_code: err.error_code(),
            outcome,
            reason,
        }),
    );
}
