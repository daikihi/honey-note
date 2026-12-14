//! トランザクション境界制御エラー（BEGIN / PREPARE / COMMIT / ROLLBACK）。
//!
//! 不変条件（Invariants）:
//! - 先行エラー後の明示的 `ROLLBACK` が失敗した場合、`TransactionError::RollbackFailed` は
//!   **元のエラーと Rollback エラーの双方を消失させずに保持**しなければならない（設計仕様 §7.5）。
//! - 先行エラーのないクリーンアップ `ROLLBACK`（例: `WriteAction::NoChange` 終了時）が失敗した場合は、
//!   架空の元エラーを作らず `original = None` として表現する。
//! - `CommitFailed`（特に `TransactionOutcome::Unknown`）は照合に必要な `transaction_id` を型付きで保持する。

use crate::domain::id::TransactionId;
use crate::error::core_error::CoreError;
use crate::error::db_error::SqliteErrorCode;
use crate::error::transaction_outcome::TransactionOutcome;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// トランザクション制御に失敗したライフサイクル段階。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionStage {
    Begin,
    Prepare,
    Commit,
    Rollback,
}

/// トランザクション制御の失敗を表現するエラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TransactionError {
    /// トランザクション開始失敗（例: `BEGIN IMMEDIATE` が `SQLITE_BUSY` でタイムアウト）。
    #[error("transaction begin failed (code={sqlite_code:?}): {message}")]
    BeginFailed {
        sqlite_code: Option<SqliteErrorCode>,
        message: String,
    },

    /// `COMMIT` 制御の失敗（成否を断定できない場合は `outcome = TransactionOutcome::Unknown` と `transaction_id` を保持）。
    #[error("transaction commit failed (tx={transaction_id:?}, outcome={outcome}, code={sqlite_code:?}): {message}")]
    CommitFailed {
        transaction_id: Option<TransactionId>,
        outcome: TransactionOutcome,
        sqlite_code: Option<SqliteErrorCode>,
        message: String,
    },

    /// 明示的 `ROLLBACK` 失敗（先行エラーがある場合は元エラーと Rollback エラーの双方を保持、ない場合は `original = None`）。
    #[error("transaction rollback failed (code={rollback_sqlite_code:?}): rollback_error='{rollback_message}', original_error='{original:?}'")]
    RollbackFailed {
        original: Option<Box<CoreError>>,
        rollback_sqlite_code: Option<SqliteErrorCode>,
        rollback_message: String,
    },
}

impl TransactionError {
    /// 失敗が発生したトランザクション段階（`TransactionStage`）を返す。
    pub const fn stage(&self) -> TransactionStage {
        match self {
            Self::BeginFailed { .. } => TransactionStage::Begin,
            Self::CommitFailed { .. } => TransactionStage::Commit,
            Self::RollbackFailed { .. } => TransactionStage::Rollback,
        }
    }

    /// このエラーが示す最終観測結果（`TransactionOutcome`）を返す。
    pub const fn outcome(&self) -> TransactionOutcome {
        match self {
            Self::BeginFailed { .. } => TransactionOutcome::NotStarted,
            Self::CommitFailed { outcome, .. } => *outcome,
            Self::RollbackFailed { .. } => TransactionOutcome::RollbackFailed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TransactionError, TransactionStage};
    use crate::domain::id::TransactionId;
    use crate::error::{
        CoreError, JournalError, JournalErrorKind, SqliteErrorCode, TransactionOutcome,
    };

    /// Rollback 失敗時に元エラーと Rollback エラーの双方を消失させず保持し、先行エラーなしの失敗も表現できること
    #[test]
    fn rollback_failed_preserves_both_original_and_rollback_errors() {
        let original: CoreError = CoreError::Journal(JournalError::new(
            JournalErrorKind::SyncFailed,
            Some("recovery-000001.open".to_string()),
            Some(128),
            "disk sync failed",
        ));

        let err: TransactionError = TransactionError::RollbackFailed {
            original: Some(Box::new(original.clone())),
            rollback_sqlite_code: SqliteErrorCode::from_code_str("5"),
            rollback_message: "database is locked during rollback".to_string(),
        };

        assert_eq!(err.stage(), TransactionStage::Rollback);
        assert_eq!(err.outcome(), TransactionOutcome::RollbackFailed);

        match &err {
            TransactionError::RollbackFailed {
                original: Some(preserved),
                rollback_sqlite_code,
                rollback_message,
            } => {
                assert_eq!(**preserved, original);
                assert_eq!(
                    rollback_sqlite_code.map(|c: SqliteErrorCode| c.primary_code),
                    Some(SqliteErrorCode::SQLITE_BUSY)
                );
                assert!(rollback_message.contains("locked"));
            }
            _ => panic!("expected RollbackFailed with original error"),
        }

        let display: String = err.to_string();
        assert!(display.contains("disk sync failed"));
        assert!(display.contains("database is locked during rollback"));

        // 先行エラーがないクリーンアップ時の Rollback 失敗では original = None となる。
        let standalone: TransactionError = TransactionError::RollbackFailed {
            original: None,
            rollback_sqlite_code: SqliteErrorCode::from_code_str("5"),
            rollback_message: "rollback busy during no-op cleanup".to_string(),
        };
        assert_eq!(standalone.outcome(), TransactionOutcome::RollbackFailed);
        assert!(matches!(
            standalone,
            TransactionError::RollbackFailed { original: None, .. }
        ));
    }

    /// Commit 失敗時の成否不明状態（Unknown）と照合用 transaction_id を正確に保持すること
    #[test]
    fn commit_failed_preserves_uncertain_outcome() {
        let tx_id: TransactionId = TransactionId::new_v4();
        let err: TransactionError = TransactionError::CommitFailed {
            transaction_id: Some(tx_id),
            outcome: TransactionOutcome::Unknown,
            sqlite_code: None,
            message: "connection dropped during commit".to_string(),
        };
        assert_eq!(err.stage(), TransactionStage::Commit);
        assert_eq!(err.outcome(), TransactionOutcome::Unknown);
        match err {
            TransactionError::CommitFailed {
                transaction_id, ..
            } => assert_eq!(transaction_id, Some(tx_id)),
            _ => panic!("expected CommitFailed"),
        }
    }
}
