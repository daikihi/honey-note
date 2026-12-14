//! 共通書き込みトランザクション管理（`TransactionManager`）。
//!
//! 責務（設計仕様 §6.2 / §6.3 / §7.7）:
//! 1. SQLite `BEGIN IMMEDIATE` により書き込みトランザクションを開始する。
//! 2. `tx_runtime_context` の `replay_mode == 0` および `tx_change_buffer` の初期空状態を確認する。
//! 3. コールバックへ `&mut WriteTransaction` を渡し、ビジネス書き込みを実行する。
//! 4. `WriteAction::NoChange(v)` の場合は `tx_change_buffer` 空・`CommitSeq` 未採番を確認のうえ
//!    クリーンに `ROLLBACK` し、`RecoveryJournal` へは書き込まず終了する。
//! 5. `WriteAction::Commit(v)` の場合は：
//!    - 未採番であれば `db_transactions` へ 1 行挿入して `CommitSeq` を 1 つ仮割当する。
//!    - 監査トリガーが `tx_change_buffer` へ蓄積した全変更行を `seq ASC` で回収して `Vec<DbChange>` を構築する。
//!    - `tx_change_buffer` を空にし、`tx_runtime_context` をクリアする。
//!    - **`transaction.prepared` を `RecoveryJournal` へ耐久同期（`append_and_sync`）する。**
//!      失敗した場合は SQLite を明示的に `ROLLBACK` し、決して `COMMIT` しない。
//!    - SQLite `COMMIT` を実行し、成功後に `transaction.commit_observed` を耐久記録する。
//!    - 失敗時は明示 `ROLLBACK` を実行し、Rollback 失敗時は元エラー＋Rollback エラーの双方を保持する。
//!    - `COMMIT` 成否不明時は `transaction.commit_uncertain`（`outcome = Unknown`）を記録する。

use crate::clock::{Clock, JstDateTime};
use crate::domain::id::{CommitSeq, OperationId, TransactionId};
use crate::error::{
    CoreError, DataIntegrityError, ErrorCode, JournalError, SqliteErrorCode, TransactionError,
    TransactionOutcome, TransactionStage,
};
use crate::logging::event::{
    EventEnvelope, LogEvent, OperationAcceptedPayload, TransactionCommitObservedPayload,
    TransactionCommitUncertainPayload, TransactionFailedPayload, TransactionPreparedPayload,
    TransactionRollbackFailedPayload, TransactionRolledBackPayload,
};
use crate::logging::journal::{JournalDiagnosticSink, JournalSink, StderrDiagnosticSink};
use crate::logging::{LogContext, OperationLogger};
use crate::persistence::transaction::db_change::DbChange;
use crate::persistence::transaction::write_action::{WriteAction, WriteExecutionResult};
use crate::persistence::transaction::write_tx::WriteTransaction;
use serde_json::json;
use sqlx::pool::PoolConnection;
use sqlx::sqlite::SqliteRow;
use sqlx::{Connection, Row, Sqlite, SqlitePool, Transaction};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// テスト用の障害注入フック（本番では `NoopTransactionFaultInjector` を使用）。
pub trait TransactionFaultInjector: Send + Sync {
    /// 明示的 `ROLLBACK` 実行直前に呼ばれるフック（`Err` を返すと Rollback 失敗をシミュレート）。
    fn before_rollback(&self, _tx_id: TransactionId) -> Result<(), CoreError> {
        Ok(())
    }

    /// `transaction.prepared` 耐久同期直後・SQLite `COMMIT` 実行直前に呼ばれるフック。
    /// `Err` を返すと `COMMIT` 境界の成否不明障害（`Unknown`）をシミュレートする。
    fn before_commit(&self, _tx_id: TransactionId, _commit_seq: CommitSeq) -> Result<(), CoreError> {
        Ok(())
    }

    /// SQLite `COMMIT` 成功直後・`transaction.commit_observed` 記録直前に呼ばれるフック。
    /// `Err` を返すと `COMMIT` 直後の観測欠落（成否不明 `Unknown`）をシミュレートする。
    fn after_commit_before_observed(
        &self,
        _tx_id: TransactionId,
        _commit_seq: CommitSeq,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}

/// 障害注入を行わない既定の実装。
#[derive(Debug, Default)]
pub struct NoopTransactionFaultInjector;

impl TransactionFaultInjector for NoopTransactionFaultInjector {}

/// HoneyNote v2 の全 DB 書き込みを統制する共通トランザクションマネージャ。
pub struct TransactionManager {
    pool: SqlitePool,
    clock: Arc<dyn Clock>,
    operation_logger: Arc<dyn OperationLogger>,
    recovery_journal: Arc<dyn JournalSink>,
    diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    fault_injector: Arc<dyn TransactionFaultInjector>,
}

impl TransactionManager {
    /// 標準構成（障害注入なし・`stderr` 診断出力）で `TransactionManager` を構築する。
    pub fn new(
        pool: SqlitePool,
        clock: Arc<dyn Clock>,
        operation_logger: Arc<dyn OperationLogger>,
        recovery_journal: Arc<dyn JournalSink>,
    ) -> Self {
        Self {
            pool,
            clock,
            operation_logger,
            recovery_journal,
            diagnostic_sink: Arc::new(StderrDiagnosticSink),
            fault_injector: Arc::new(NoopTransactionFaultInjector),
        }
    }

    /// テスト・検証用途向けに独立診断シンクを差し替える。
    pub fn with_diagnostic_sink(
        mut self,
        diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    ) -> Self {
        self.diagnostic_sink = diagnostic_sink;
        self
    }

    /// テスト・障害注入用途向けに `TransactionFaultInjector` を差し替える。
    pub fn with_fault_injector(
        mut self,
        fault_injector: Arc<dyn TransactionFaultInjector>,
    ) -> Self {
        self.fault_injector = fault_injector;
        self
    }

    /// 検証・正規化済み Command（`operation.accepted`）を `RecoveryJournal` へ耐久同期し、
    /// `OperationLogger` へも記録する（設計仕様 §7.7 Step 2）。
    ///
    /// この呼び出しが `Err` を返した場合、上位 UseCase は DB 書き込みを開始してはならない。
    pub fn record_operation_accepted(
        &self,
        context: &LogContext,
        payload: OperationAcceptedPayload,
    ) -> Result<(), CoreError> {
        let now: JstDateTime = self.clock.now();
        let envelope: EventEnvelope =
            EventEnvelope::new(now, context.clone(), LogEvent::OperationAccepted(payload));
        let bytes: Vec<u8> = serialize_envelope(&envelope)?;
        self.recovery_journal.append_and_sync(&bytes).map_err(|err| {
            self.emit_diagnostic("record_operation_accepted", &err);
            CoreError::Journal(err)
        })?;
        self.log_operational(&envelope);
        Ok(())
    }

    /// 書き込みトランザクションを実行し、`CommitSeq`・監査変更収集・`RecoveryJournal` 同期・
    /// `COMMIT` / `ROLLBACK` ライフサイクルを一元統制する。
    pub async fn execute_write<T, F>(
        &self,
        operation_name: impl Into<String>,
        base_context: LogContext,
        operation: F,
    ) -> Result<WriteExecutionResult<T>, CoreError>
    where
        F: for<'tx, 'conn> FnOnce(
            &'tx mut WriteTransaction<'conn>,
        ) -> Pin<
            Box<dyn Future<Output = Result<WriteAction<T>, CoreError>> + Send + 'tx>,
        >,
    {
        let operation_name: String = operation_name.into();
        let transaction_id: TransactionId = TransactionId::new_v4();
        let operation_id: OperationId = base_context
            .operation_id
            .unwrap_or_else(OperationId::new_v4);
        let started_at: JstDateTime = self.clock.now();
        let tx_context: LogContext = base_context
            .with_operation_id(operation_id)
            .with_transaction_id(transaction_id);

        // 1. 接続取得および BEGIN IMMEDIATE 開始。
        let mut conn: PoolConnection<Sqlite> = match self.pool.acquire().await {
            Ok(c) => c,
            Err(sqlx_err) => {
                return Err(self.handle_begin_error(
                    &tx_context,
                    transaction_id,
                    sqlx_err,
                    "failed to acquire sqlite connection for BEGIN IMMEDIATE",
                ));
            }
        };

        let mut raw_tx: Transaction<'_, Sqlite> = match conn.begin_with("BEGIN IMMEDIATE").await {
            Ok(t) => t,
            Err(sqlx_err) => {
                return Err(self.handle_begin_error(
                    &tx_context,
                    transaction_id,
                    sqlx_err,
                    "BEGIN IMMEDIATE failed",
                ));
            }
        };

        // 2. 開始前不変条件検証: replay_mode == 0 かつ tx_change_buffer が空であること。
        if let Err(preflight_err) =
            verify_and_init_runtime_context(&mut raw_tx, transaction_id).await
        {
            return Err(self
                .rollback_with_error(
                    raw_tx,
                    &tx_context,
                    transaction_id,
                    TransactionStage::Begin,
                    preflight_err,
                )
                .await);
        }

        // 3. WriteTransaction を構築してコールバックへ渡す（Commit 権限は渡さない）。
        let mut wtx: WriteTransaction<'_> = WriteTransaction::new(
            raw_tx,
            transaction_id,
            operation_id,
            operation_name.clone(),
            tx_context.actor_user_id,
            tx_context.clone(),
            started_at,
        );

        let action_result: Result<WriteAction<T>, CoreError> = operation(&mut wtx).await;
        let action: WriteAction<T> = match action_result {
            Ok(act) => act,
            Err(op_err) => {
                let final_ctx: LogContext = wtx.context().clone();
                let raw_tx_for_rb: Transaction<'_, Sqlite> = wtx.into_inner();
                return Err(self
                    .rollback_with_error(
                        raw_tx_for_rb,
                        &final_ctx,
                        transaction_id,
                        TransactionStage::Prepare,
                        op_err,
                    )
                    .await);
            }
        };

        match action {
            WriteAction::NoChange(value) => {
                // NoChange では CommitSeq 未採番・tx_change_buffer 空であることを安全確認する。
                let provisional_exists: bool = wtx.provisional_commit_seq().is_some();
                let buffer_count_res: Result<i64, CoreError> =
                    sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
                        .fetch_one(wtx.conn())
                        .await
                        .map_err(CoreError::from_sqlx);

                let final_ctx: LogContext = wtx.context().clone();
                let raw_tx_for_rb: Transaction<'_, Sqlite> = wtx.into_inner();

                let buffer_count: i64 = match buffer_count_res {
                    Ok(cnt) => cnt,
                    Err(err) => {
                        return Err(self
                            .rollback_with_error(
                                raw_tx_for_rb,
                                &final_ctx,
                                transaction_id,
                                TransactionStage::Prepare,
                                err,
                            )
                            .await);
                    }
                };

                if provisional_exists || buffer_count > 0 {
                    let violation: CoreError = CoreError::DataIntegrity(DataIntegrityError::new(
                        "TransactionManager::execute_write",
                        "WriteAction::NoChange",
                        format!(
                            "NoChange returned after mutations occurred (provisional_commit_seq={provisional_exists}, tx_change_buffer_rows={buffer_count})"
                        ),
                    ));
                    return Err(self
                        .rollback_with_error(
                            raw_tx_for_rb,
                            &final_ctx,
                            transaction_id,
                            TransactionStage::Prepare,
                            violation,
                        )
                        .await);
                }

                // 変更なしのままクリーンに ROLLBACK して終了する（CommitSeq 未進行・Journal 書込なし）。
                self.execute_explicit_rollback(
                    raw_tx_for_rb,
                    &final_ctx,
                    transaction_id,
                    None,
                    "no-op transaction cleanup",
                )
                .await?;

                Ok(WriteExecutionResult {
                    value,
                    transaction_id,
                    commit_seq: None,
                    outcome: TransactionOutcome::RolledBack,
                    changes: Vec::new(),
                })
            }
            WriteAction::Commit(value) => {
                // 4. CommitSeq 未採番であればここで db_transactions へ 1 行挿入して採番する。
                let commit_seq: CommitSeq = match wtx.ensure_commit_seq().await {
                    Ok(seq) => seq,
                    Err(err) => {
                        let final_ctx: LogContext = wtx.context().clone();
                        let raw_tx_for_rb: Transaction<'_, Sqlite> = wtx.into_inner();
                        return Err(self
                            .rollback_with_error(
                                raw_tx_for_rb,
                                &final_ctx,
                                transaction_id,
                                TransactionStage::Prepare,
                                err,
                            )
                            .await);
                    }
                };

                let commit_ctx: LogContext = wtx.context().clone().with_commit_seq(commit_seq);

                // 5. 監査トリガーが蓄積した tx_change_buffer を回収し、バッファと制御コンテキストをクリアする。
                let changes: Vec<DbChange> = match drain_change_buffer_and_reset_context(&mut wtx).await {
                    Ok(c) => c,
                    Err(err) => {
                        let raw_tx_for_rb: Transaction<'_, Sqlite> = wtx.into_inner();
                        return Err(self
                            .rollback_with_error(
                                raw_tx_for_rb,
                                &commit_ctx,
                                transaction_id,
                                TransactionStage::Prepare,
                                err,
                            )
                            .await);
                    }
                };

                if changes.is_empty() {
                    let violation: CoreError = CoreError::DataIntegrity(DataIntegrityError::new(
                        "tx_change_buffer",
                        "changes",
                        "Commit requested but tx_change_buffer captured zero rows (audit triggers may be disabled)",
                    ));
                    let raw_tx_for_rb: Transaction<'_, Sqlite> = wtx.into_inner();
                    return Err(self
                        .rollback_with_error(
                            raw_tx_for_rb,
                            &commit_ctx,
                            transaction_id,
                            TransactionStage::Prepare,
                            violation,
                        )
                        .await);
                }

                let raw_tx_to_commit: Transaction<'_, Sqlite> = wtx.into_inner();
                let change_count: usize = changes.len();

                // 6. COMMIT 前に transaction.prepared を RecoveryJournal へ耐久同期する。
                let prepared_env: EventEnvelope = EventEnvelope::new(
                    self.clock.now(),
                    commit_ctx.clone(),
                    LogEvent::TransactionPrepared(TransactionPreparedPayload {
                        transaction_id,
                        provisional_commit_seq: commit_seq,
                        operation_name: operation_name.clone(),
                        changes: changes.clone(),
                    }),
                );

                let prepared_bytes: Vec<u8> = match serialize_envelope(&prepared_env) {
                    Ok(b) => b,
                    Err(err) => {
                        return Err(self
                            .rollback_with_error(
                                raw_tx_to_commit,
                                &commit_ctx,
                                transaction_id,
                                TransactionStage::Prepare,
                                err,
                            )
                            .await);
                    }
                };

                if let Err(journal_err) = self.recovery_journal.append_and_sync(&prepared_bytes) {
                    self.emit_diagnostic("transaction_prepared_sync", &journal_err);
                    return Err(self
                        .rollback_with_error(
                            raw_tx_to_commit,
                            &commit_ctx,
                            transaction_id,
                            TransactionStage::Prepare,
                            CoreError::Journal(journal_err),
                        )
                        .await);
                }
                self.log_operational(&prepared_env);

                // 7. COMMIT 実行（障害注入フックおよび実 SQLite COMMIT）。
                if let Err(injected_err) = self
                    .fault_injector
                    .before_commit(transaction_id, commit_seq)
                {
                    // prepared 同期直後・COMMIT 境界の成否不明障害として処理する。
                    // テストの次操作へロックを残さないよう同期ロールバックしつつ、
                    // 記録および戻り値は必ず Unknown（成否不明）として扱う。
                    let _ = raw_tx_to_commit.rollback().await;
                    let sqlite_code: Option<SqliteErrorCode> = extract_sqlite_code(&injected_err);
                    let reason: String = injected_err.to_string();
                    self.record_commit_uncertain(
                        &commit_ctx,
                        transaction_id,
                        commit_seq,
                        sqlite_code,
                        reason.clone(),
                    );
                    return Err(CoreError::Transaction(TransactionError::CommitFailed {
                        outcome: TransactionOutcome::Unknown,
                        sqlite_code,
                        message: reason,
                    }));
                }

                if let Err(sqlx_commit_err) = raw_tx_to_commit.commit().await {
                    let mapped: CoreError = CoreError::from_sqlx(sqlx_commit_err);
                    let sqlite_code: Option<SqliteErrorCode> = extract_sqlite_code(&mapped);
                    let reason: String = mapped.to_string();
                    self.record_commit_uncertain(
                        &commit_ctx,
                        transaction_id,
                        commit_seq,
                        sqlite_code,
                        reason.clone(),
                    );
                    return Err(CoreError::Transaction(TransactionError::CommitFailed {
                        outcome: TransactionOutcome::Unknown,
                        sqlite_code,
                        message: reason,
                    }));
                }

                // 8. COMMIT 成功直後・commit_observed 記録前の障害注入（COMMIT 直後クラッシュ相当）。
                if let Err(after_commit_err) = self
                    .fault_injector
                    .after_commit_before_observed(transaction_id, commit_seq)
                {
                    let sqlite_code: Option<SqliteErrorCode> =
                        extract_sqlite_code(&after_commit_err);
                    let reason: String = after_commit_err.to_string();
                    self.record_commit_uncertain(
                        &commit_ctx,
                        transaction_id,
                        commit_seq,
                        sqlite_code,
                        reason.clone(),
                    );
                    return Err(CoreError::Transaction(TransactionError::CommitFailed {
                        outcome: TransactionOutcome::Unknown,
                        sqlite_code,
                        message: reason,
                    }));
                }

                // 9. transaction.commit_observed を RecoveryJournal へ耐久同期し、OperationLogger へ記録する。
                let observed_env: EventEnvelope = EventEnvelope::new(
                    self.clock.now(),
                    commit_ctx.clone(),
                    LogEvent::TransactionCommitObserved(TransactionCommitObservedPayload {
                        transaction_id,
                        commit_seq,
                        outcome: TransactionOutcome::Committed,
                        change_count,
                    }),
                );

                let observed_bytes: Vec<u8> = match serialize_envelope(&observed_env) {
                    Ok(b) => b,
                    Err(err) => {
                        let reason: String =
                            format!("failed to serialize commit_observed after SQLite COMMIT: {err}");
                        self.record_commit_uncertain(
                            &commit_ctx,
                            transaction_id,
                            commit_seq,
                            None,
                            reason.clone(),
                        );
                        return Err(CoreError::Transaction(TransactionError::CommitFailed {
                            outcome: TransactionOutcome::Unknown,
                            sqlite_code: None,
                            message: reason,
                        }));
                    }
                };

                if let Err(journal_err) = self.recovery_journal.append_and_sync(&observed_bytes) {
                    self.emit_diagnostic("transaction_commit_observed_sync", &journal_err);
                    let reason: String = format!(
                        "SQLite COMMIT succeeded but failed to sync transaction.commit_observed: {journal_err}"
                    );
                    self.record_commit_uncertain(
                        &commit_ctx,
                        transaction_id,
                        commit_seq,
                        None,
                        reason.clone(),
                    );
                    return Err(CoreError::Transaction(TransactionError::CommitFailed {
                        outcome: TransactionOutcome::Unknown,
                        sqlite_code: None,
                        message: reason,
                    }));
                }
                self.log_operational(&observed_env);

                Ok(WriteExecutionResult {
                    value,
                    transaction_id,
                    commit_seq: Some(commit_seq),
                    outcome: TransactionOutcome::Committed,
                    changes,
                })
            }
        }
    }

    fn handle_begin_error(
        &self,
        context: &LogContext,
        transaction_id: TransactionId,
        sqlx_err: sqlx::Error,
        prefix: &str,
    ) -> CoreError {
        let mapped: CoreError = CoreError::from_sqlx(sqlx_err);
        let sqlite_code: Option<SqliteErrorCode> = extract_sqlite_code(&mapped);
        let message: String = format!("{prefix}: {mapped}");
        let tx_err: CoreError = CoreError::Transaction(TransactionError::BeginFailed {
            sqlite_code,
            message: message.clone(),
        });

        let failed_env: EventEnvelope = EventEnvelope::new(
            self.clock.now(),
            context.clone(),
            LogEvent::TransactionFailed(TransactionFailedPayload {
                transaction_id,
                stage: TransactionStage::Begin,
                error_code: ErrorCode::TransactionError,
                outcome: TransactionOutcome::NotStarted,
                sqlite_code,
                reason: message,
            }),
        );
        self.log_operational(&failed_env);
        tx_err
    }

    async fn rollback_with_error(
        &self,
        raw_tx: Transaction<'_, Sqlite>,
        context: &LogContext,
        transaction_id: TransactionId,
        stage: TransactionStage,
        original_error: CoreError,
    ) -> CoreError {
        let orig_code: ErrorCode = original_error.error_code();
        let orig_sqlite_code: Option<SqliteErrorCode> = extract_sqlite_code(&original_error);
        let orig_reason: String = original_error.to_string();

        match self
            .execute_explicit_rollback(
                raw_tx,
                context,
                transaction_id,
                Some(&original_error),
                &orig_reason,
            )
            .await
        {
            Ok(()) => {
                let failed_env: EventEnvelope = EventEnvelope::new(
                    self.clock.now(),
                    context.clone(),
                    LogEvent::TransactionFailed(TransactionFailedPayload {
                        transaction_id,
                        stage,
                        error_code: orig_code,
                        outcome: TransactionOutcome::RolledBack,
                        sqlite_code: orig_sqlite_code,
                        reason: orig_reason,
                    }),
                );
                self.log_operational(&failed_env);
                original_error
            }
            Err(rb_combined_err) => {
                let failed_env: EventEnvelope = EventEnvelope::new(
                    self.clock.now(),
                    context.clone(),
                    LogEvent::TransactionFailed(TransactionFailedPayload {
                        transaction_id,
                        stage,
                        error_code: orig_code,
                        outcome: TransactionOutcome::RollbackFailed,
                        sqlite_code: orig_sqlite_code,
                        reason: orig_reason,
                    }),
                );
                self.log_operational(&failed_env);
                rb_combined_err
            }
        }
    }

    async fn execute_explicit_rollback(
        &self,
        raw_tx: Transaction<'_, Sqlite>,
        context: &LogContext,
        transaction_id: TransactionId,
        original_error: Option<&CoreError>,
        reason: &str,
    ) -> Result<(), CoreError> {
        let injected_rb_err: Option<CoreError> =
            self.fault_injector.before_rollback(transaction_id).err();

        let actual_rb_res: Result<(), sqlx::Error> = raw_tx.rollback().await;

        let rollback_failure: Option<(Option<SqliteErrorCode>, String)> =
            if let Some(inj) = injected_rb_err {
                Some((extract_sqlite_code(&inj), inj.to_string()))
            } else if let Err(sqlx_rb_err) = actual_rb_res {
                let mapped: CoreError = CoreError::from_sqlx(sqlx_rb_err);
                Some((extract_sqlite_code(&mapped), mapped.to_string()))
            } else {
                None
            };

        if let Some((rb_sqlite_code, rb_msg)) = rollback_failure {
            let preserved_original: CoreError = original_error.cloned().unwrap_or_else(|| {
                CoreError::Transaction(TransactionError::BeginFailed {
                    sqlite_code: rb_sqlite_code,
                    message: reason.to_string(),
                })
            });
            let orig_code: ErrorCode = preserved_original.error_code();
            let orig_msg: String = preserved_original.to_string();

            let rb_failed_env: EventEnvelope = EventEnvelope::new(
                self.clock.now(),
                context.clone(),
                LogEvent::TransactionRollbackFailed(TransactionRollbackFailedPayload {
                    transaction_id,
                    outcome: TransactionOutcome::RollbackFailed,
                    original_error_code: orig_code,
                    original_error: orig_msg,
                    rollback_sqlite_code: rb_sqlite_code,
                    rollback_error: rb_msg.clone(),
                }),
            );
            self.log_operational(&rb_failed_env);

            return Err(CoreError::Transaction(TransactionError::RollbackFailed {
                original: Box::new(preserved_original),
                rollback_sqlite_code: rb_sqlite_code,
                rollback_message: rb_msg,
            }));
        }

        if original_error.is_some() {
            let rb_env: EventEnvelope = EventEnvelope::new(
                self.clock.now(),
                context.clone(),
                LogEvent::TransactionRolledBack(TransactionRolledBackPayload {
                    transaction_id,
                    outcome: TransactionOutcome::RolledBack,
                    reason: reason.to_string(),
                }),
            );
            self.log_operational(&rb_env);
        }

        Ok(())
    }

    fn record_commit_uncertain(
        &self,
        context: &LogContext,
        transaction_id: TransactionId,
        provisional_commit_seq: CommitSeq,
        sqlite_code: Option<SqliteErrorCode>,
        reason: String,
    ) {
        let uncertain_env: EventEnvelope = EventEnvelope::new(
            self.clock.now(),
            context.clone(),
            LogEvent::TransactionCommitUncertain(TransactionCommitUncertainPayload {
                transaction_id,
                provisional_commit_seq,
                outcome: TransactionOutcome::Unknown,
                sqlite_code,
                reason,
            }),
        );
        self.log_operational(&uncertain_env);

        match serialize_envelope(&uncertain_env) {
            Ok(bytes) => {
                if let Err(err) = self.recovery_journal.append_and_sync(&bytes) {
                    self.emit_diagnostic("transaction_commit_uncertain_sync", &err);
                }
            }
            Err(err) => {
                let je: JournalError = JournalError::new(
                    crate::error::JournalErrorKind::WriteFailed,
                    None,
                    None,
                    format!("failed to serialize commit_uncertain event: {err}"),
                );
                self.emit_diagnostic("transaction_commit_uncertain_serialize", &je);
            }
        }
    }

    fn log_operational(&self, envelope: &EventEnvelope) {
        if let Err(err) = self.operation_logger.record(envelope) {
            self.emit_diagnostic("operation_logger_record", &err);
        }
    }

    fn emit_diagnostic(&self, stage: &str, err: &JournalError) {
        let payload: serde_json::Value = json!({
            "diagnostic": "transaction_manager_journal_error",
            "stage": stage,
            "kind": err.kind,
            "segment_name": err.segment_name,
            "byte_offset": err.byte_offset,
            "message": err.message,
        });
        self.diagnostic_sink
            .emit_diagnostic_line(&payload.to_string());
    }
}

async fn verify_and_init_runtime_context(
    raw_tx: &mut Transaction<'_, Sqlite>,
    transaction_id: TransactionId,
) -> Result<(), CoreError> {
    let replay_mode: Option<i64> =
        sqlx::query_scalar("SELECT replay_mode FROM tx_runtime_context WHERE id = 1")
            .fetch_optional(&mut **raw_tx)
            .await
            .map_err(CoreError::from_sqlx)?;

    match replay_mode {
        Some(0) => {}
        Some(other) => {
            return Err(CoreError::DataIntegrity(DataIntegrityError::new(
                "tx_runtime_context",
                "replay_mode",
                format!("normal write transaction cannot start while replay_mode = {other}"),
            )));
        }
        None => {
            return Err(CoreError::DataIntegrity(DataIntegrityError::new(
                "tx_runtime_context",
                "id",
                "tx_runtime_context control row (id = 1) is missing",
            )));
        }
    }

    let leftover_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&mut **raw_tx)
        .await
        .map_err(CoreError::from_sqlx)?;
    if leftover_rows != 0 {
        return Err(CoreError::DataIntegrity(DataIntegrityError::new(
            "tx_change_buffer",
            "count",
            format!("tx_change_buffer must be empty at transaction start, found {leftover_rows} rows"),
        )));
    }

    let tx_id_str: String = transaction_id.to_string();
    sqlx::query(
        "UPDATE tx_runtime_context \
         SET active_transaction_id = ?, active_commit_seq = NULL \
         WHERE id = 1",
    )
    .bind(&tx_id_str)
    .execute(&mut **raw_tx)
    .await
    .map_err(CoreError::from_sqlx)?;

    Ok(())
}

async fn drain_change_buffer_and_reset_context(
    wtx: &mut WriteTransaction<'_>,
) -> Result<Vec<DbChange>, CoreError> {
    let rows: Vec<SqliteRow> = sqlx::query(
        "SELECT table_name, op, record_key_json, before_json, after_json \
         FROM tx_change_buffer \
         ORDER BY seq ASC",
    )
    .fetch_all(wtx.conn())
    .await
    .map_err(CoreError::from_sqlx)?;

    let mut changes: Vec<DbChange> = Vec::with_capacity(rows.len());
    for (idx, row) in rows.iter().enumerate() {
        let change_index: u32 = u32::try_from(idx).map_err(|_| {
            CoreError::DataIntegrity(DataIntegrityError::new(
                "tx_change_buffer",
                "change_index",
                format!("change count exceeds u32::MAX at index {idx}"),
            ))
        })?;
        let table_name: String = row.try_get("table_name").map_err(CoreError::from_sqlx)?;
        let op_raw: String = row.try_get("op").map_err(CoreError::from_sqlx)?;
        let record_key_json: String = row
            .try_get("record_key_json")
            .map_err(CoreError::from_sqlx)?;
        let before_json: Option<String> =
            row.try_get("before_json").map_err(CoreError::from_sqlx)?;
        let after_json: Option<String> = row.try_get("after_json").map_err(CoreError::from_sqlx)?;

        let change: DbChange = DbChange::from_buffer_row(
            change_index,
            table_name,
            &op_raw,
            &record_key_json,
            before_json.as_deref(),
            after_json.as_deref(),
        )?;
        changes.push(change);
    }

    sqlx::query("DELETE FROM tx_change_buffer")
        .execute(wtx.conn())
        .await
        .map_err(CoreError::from_sqlx)?;

    sqlx::query(
        "UPDATE tx_runtime_context \
         SET active_transaction_id = NULL, active_commit_seq = NULL \
         WHERE id = 1",
    )
    .execute(wtx.conn())
    .await
    .map_err(CoreError::from_sqlx)?;

    Ok(changes)
}

fn serialize_envelope(envelope: &EventEnvelope) -> Result<Vec<u8>, CoreError> {
    envelope.to_json_bytes().map_err(|err| {
        CoreError::Journal(JournalError::new(
            crate::error::JournalErrorKind::WriteFailed,
            None,
            None,
            format!("failed to serialize EventEnvelope: {err}"),
        ))
    })
}

fn extract_sqlite_code(err: &CoreError) -> Option<SqliteErrorCode> {
    match err {
        CoreError::DbConstraint(e) => e.sqlite_code,
        CoreError::DbOperation(e) => e.sqlite_code,
        CoreError::Transaction(TransactionError::BeginFailed { sqlite_code, .. }) => *sqlite_code,
        CoreError::Transaction(TransactionError::CommitFailed { sqlite_code, .. }) => *sqlite_code,
        CoreError::Transaction(TransactionError::RollbackFailed {
            rollback_sqlite_code,
            ..
        }) => *rollback_sqlite_code,
        _ => None,
    }
}
