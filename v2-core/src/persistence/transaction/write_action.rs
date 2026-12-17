//! `TransactionManager::execute_write` のコールバック戻り値と実行結果型（`WriteAction` / `WriteExecutionResult`）。
//!
//! 責務:
//! - 呼び出し元（UseCase / Repository）が書き込み確定（`Commit`）か無変更終了（`NoChange`）かを
//!   型レベルで明示できるようにする。
//! - `NoChange` 時は `CommitSeq` を進めず、`RecoveryJournal` へも書き込まない。

use crate::domain::id::{CommitSeq, TransactionId};
use crate::error::TransactionOutcome;
use crate::persistence::transaction::db_change::DbChange;

/// 書き込みトランザクションコールバックの終了指示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteAction<T> {
    /// 変更を確定する（`CommitSeq` 採番 → `transaction.prepared` 耐久同期 → `COMMIT`）。
    Commit(T),
    /// DB 変更を行わず終了する（`tx_change_buffer` 空確認 → `CommitSeq` 未進行 → `ROLLBACK`）。
    NoChange(T),
}

/// `TransactionManager::execute_write` が正常完了した際に返す実行結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteExecutionResult<T> {
    /// コールバックが生成したドメイン／アプリケーション結果値。
    pub value: T,
    /// 今回の書き込み試行に採番された `TransactionId`。
    pub transaction_id: TransactionId,
    /// 確定した論理クロック（`WriteAction::NoChange` 時は `None`）。
    pub commit_seq: Option<CommitSeq>,
    /// トランザクション最終観測結果（`Committed` または `NoChange` 時の `RolledBack`）。
    pub outcome: TransactionOutcome,
    /// 監査トリガーで収集された行単位 DB 変更一覧（`NoChange` 時は空）。
    pub changes: Vec<DbChange>,
}
