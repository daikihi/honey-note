//! T-09: `TransactionManager` × `RecoveryJournal` 障害注入統合テスト。
//!
//! 検証対象:
//! - `transaction.prepared` の同期失敗時に SQLite が確実に未 COMMIT（Rollback）され、
//!   独立診断チャネル（stderr 相当）へ構造化エラーが出力されること。
//! - 先行エラー後の明示的 Rollback が失敗した場合、元エラーと Rollback エラーの双方を
//!   `TransactionError::RollbackFailed` および `transaction.rollback_failed` に保持すること。
//! - `transaction.prepared` 同期直後の COMMIT 境界障害で `transaction.commit_uncertain`
//!   （`outcome = Unknown`）が記録されること。
//! - SQLite `COMMIT` 成功直後の観測失敗（または `commit_observed` 同期失敗）でも
//!   `RolledBack` と偽らず `outcome = Unknown`＋`transaction.commit_uncertain` を報告すること。
//! - `BEGIN IMMEDIATE` のロック競合時に `SQLITE_BUSY` コード付き `TransactionError::BeginFailed` を返すこと。

mod common;

use common::fault_journal::{FaultJournalSink, JournalFault};
use common::TestDb;
use serde_json::json;
use sqlx::{Connection, SqlitePool};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use v2_core::clock::{Clock, FixedJstClock, JstDateTime};
use v2_core::domain::id::{CommitSeq, TransactionId};
use v2_core::error::{
    CoreError, DbConstraintKind, DbOperationError, ErrorCode, JournalError, JournalErrorKind,
    SqliteErrorCode, TransactionError, TransactionOutcome, TransactionStage,
};
use v2_core::logging::event::{EventEnvelope, LogEvent, OperationAcceptedPayload};
use v2_core::logging::journal::{
    FileJournalSink, InMemoryDiagnosticSink, JournalReader, JournalRecord,
};
use v2_core::logging::{InMemoryOperationLogger, LogContext, OperationLogger};
use v2_core::persistence::{
    connect_pool, TransactionFaultInjector, TransactionManager, V2SqliteConfig, WriteAction,
    WriteExecutionResult, WriteTransaction,
};

fn build_clock() -> Arc<FixedJstClock> {
    let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 12, 0, 0, 0).unwrap();
    Arc::new(FixedJstClock::new(ts))
}

struct ScriptedFaultInjector {
    fail_before_rollback: bool,
    fail_before_commit: bool,
    fail_after_commit: bool,
}

impl TransactionFaultInjector for ScriptedFaultInjector {
    fn before_rollback(&self, _tx_id: TransactionId) -> Result<(), CoreError> {
        if self.fail_before_rollback {
            return Err(CoreError::DbOperation(DbOperationError {
                sqlite_code: SqliteErrorCode::from_code_str("5"),
                is_busy: true,
                message: "simulated SQLITE_BUSY during explicit rollback".to_string(),
            }));
        }
        Ok(())
    }

    fn before_commit(&self, _tx_id: TransactionId, _commit_seq: CommitSeq) -> Result<(), CoreError> {
        if self.fail_before_commit {
            return Err(CoreError::DbOperation(DbOperationError {
                sqlite_code: None,
                is_busy: false,
                message: "simulated crash right after transaction.prepared before COMMIT"
                    .to_string(),
            }));
        }
        Ok(())
    }

    fn after_commit_before_observed(
        &self,
        _tx_id: TransactionId,
        _commit_seq: CommitSeq,
    ) -> Result<(), CoreError> {
        if self.fail_after_commit {
            return Err(CoreError::DbOperation(DbOperationError {
                sqlite_code: None,
                is_busy: false,
                message: "simulated crash right after SQLite COMMIT before commit_observed"
                    .to_string(),
            }));
        }
        Ok(())
    }
}

/// [T-09] transaction.prepared 同期失敗時に SQLite が確実に Rollback され、構造化診断ログが出力されること
#[tokio::test]
async fn prepared_sync_failure_rolls_back_sqlite_and_emits_diagnostic() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

    let fault_journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    fault_journal.set_fault(JournalFault::FailSyncOnCall(1));

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        fault_journal.clone(),
    )
    .with_diagnostic_sink(diag.clone());

    let err: CoreError = manager
        .execute_write("InsertUserSyncFail", LogContext::empty(), |wtx: &mut WriteTransaction<'_>| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('sync_fail_u', 'sf_e', 'sf_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("prepared sync failure must abort transaction");

    match err {
        CoreError::Journal(je) => assert_eq!(je.kind, JournalErrorKind::SyncFailed),
        other => panic!("expected Journal(SyncFailed), got {other:?}"),
    }

    // SQLite 側は確実に Rollback されており 0 件のまま。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let tx_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM db_transactions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let buf_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 0);
    assert_eq!(tx_count, 0);
    assert_eq!(buf_count, 0);

    // OperationLogger に rolled_back と failed(JournalError / RolledBack) が記録されること。
    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionRolledBack(p) if p.outcome == TransactionOutcome::RolledBack
    )));
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionFailed(p)
            if p.error_code == ErrorCode::JournalError
                && p.outcome == TransactionOutcome::RolledBack
                && p.stage == TransactionStage::Prepare
    )));

    // 独立診断チャネル（stderr 相当）に構造化 JSON が出力されていること。
    let diag_lines: Vec<String> = diag.snapshot();
    assert!(!diag_lines.is_empty());
    assert!(diag_lines
        .iter()
        .any(|line: &String| line.contains("transaction_manager_journal_error")
            && line.contains("sync_failed")));
}

/// [T-09] Rollback 失敗時に元エラー（JournalError）と Rollback エラー（SQLITE_BUSY）の双方を消失させず保持すること
#[tokio::test]
async fn rollback_failure_preserves_both_original_error_and_rollback_error() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

    let fault_journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    fault_journal.set_fault(JournalFault::FailSyncOnCall(1));
    let injector: Arc<ScriptedFaultInjector> = Arc::new(ScriptedFaultInjector {
        fail_before_rollback: true,
        fail_before_commit: false,
        fail_after_commit: false,
    });

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        fault_journal,
    )
    .with_diagnostic_sink(diag)
    .with_fault_injector(injector);

    let err: CoreError = manager
        .execute_write("RollbackFailOp", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('rb_fail_u', 'rf_e', 'rf_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("rollback failure must return RollbackFailed");

    match err {
        CoreError::Transaction(TransactionError::RollbackFailed {
            original,
            rollback_sqlite_code,
            rollback_message,
        }) => {
            let orig: Box<CoreError> = original.expect("must preserve original JournalError");
            assert_eq!(orig.error_code(), ErrorCode::JournalError);
            assert_eq!(
                rollback_sqlite_code.map(|c: SqliteErrorCode| c.primary_code),
                Some(SqliteErrorCode::SQLITE_BUSY)
            );
            assert!(rollback_message.contains("SQLITE_BUSY"));
        }
        other => panic!("expected TransactionError::RollbackFailed, got {other:?}"),
    }

    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionRollbackFailed(p)
            if p.outcome == TransactionOutcome::RollbackFailed
                && p.original_error_code == Some(ErrorCode::JournalError)
                && p.original_error.is_some()
                && p.rollback_sqlite_code.map(|c| c.primary_code) == Some(SqliteErrorCode::SQLITE_BUSY)
    )));
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionFailed(p)
            if p.outcome == TransactionOutcome::RollbackFailed
                && p.error_code == ErrorCode::JournalError
    )));
}

/// [T-09] transaction.prepared 同期直後の COMMIT 境界障害で transaction.commit_uncertain (Unknown) が記録されること
#[tokio::test]
async fn failure_right_after_prepared_records_commit_uncertain() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();

    let injector: Arc<ScriptedFaultInjector> = Arc::new(ScriptedFaultInjector {
        fail_before_rollback: false,
        fail_before_commit: true,
        fail_after_commit: false,
    });

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        journal,
    )
    .with_fault_injector(injector);

    let err: CoreError = manager
        .execute_write("CrashBeforeCommit", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('uncertain_pre', 'up_e', 'up_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("crash before commit must return CommitFailed(Unknown)");

    let failed_tx_id: TransactionId = match err {
        CoreError::Transaction(TransactionError::CommitFailed {
            transaction_id,
            outcome,
            ..
        }) => {
            assert_eq!(outcome, TransactionOutcome::Unknown);
            transaction_id.expect("CommitFailed must include transaction_id for reconciliation")
        }
        other => panic!("expected CommitFailed(Unknown), got {other:?}"),
    };

    // RecoveryJournal には prepared + commit_uncertain があり、commit_observed は存在しない。
    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean journal");
    let names: Vec<&str> = records
        .iter()
        .map(|r| r.envelope.body.event_name())
        .collect();
    assert_eq!(
        names,
        vec!["transaction.prepared", "transaction.commit_uncertain"]
    );
    assert_eq!(records[0].envelope.context.transaction_id, Some(failed_tx_id));
    assert_eq!(records[1].envelope.context.transaction_id, Some(failed_tx_id));

    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 0);
}

/// [T-09] SQLite COMMIT 成功直後の観測失敗時に RolledBack と偽らず Unknown と commit_uncertain を記録すること
#[tokio::test]
async fn failure_right_after_sqlite_commit_reports_unknown_while_db_is_committed() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();

    let injector: Arc<ScriptedFaultInjector> = Arc::new(ScriptedFaultInjector {
        fail_before_rollback: false,
        fail_before_commit: false,
        fail_after_commit: true,
    });

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        journal,
    )
    .with_fault_injector(injector);

    let err: CoreError = manager
        .execute_write("CrashAfterCommit", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('uncertain_post', 'upo_e', 'upo_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("crash after commit must report CommitFailed(Unknown)");

    let failed_tx_id: TransactionId = match err {
        CoreError::Transaction(TransactionError::CommitFailed {
            transaction_id,
            outcome,
            ..
        }) => {
            assert_eq!(outcome, TransactionOutcome::Unknown);
            transaction_id.expect("CommitFailed must include transaction_id for reconciliation")
        }
        other => panic!("expected CommitFailed(Unknown), got {other:?}"),
    };

    // DB には実際に COMMIT されている（照合で db_transactions.transaction_id が確認できる状態）。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let committed_tx_id: String =
        sqlx::query_scalar("SELECT transaction_id FROM db_transactions LIMIT 1")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(user_count, 1);
    assert_eq!(committed_tx_id, failed_tx_id.to_string());

    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean journal");
    let names: Vec<&str> = records
        .iter()
        .map(|r| r.envelope.body.event_name())
        .collect();
    assert_eq!(
        names,
        vec!["transaction.prepared", "transaction.commit_uncertain"]
    );
}

/// [T-09] BEGIN IMMEDIATE が他接続の書込ロックと競合した場合に SQLITE_BUSY 付き BeginFailed を返すこと
#[tokio::test]
async fn begin_immediate_lock_contention_returns_begin_failed_with_sqlite_busy() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_clock();

    // 1. 既存接続で BEGIN IMMEDIATE 書込ロックを保持する。
    let mut lock_conn: sqlx::pool::PoolConnection<sqlx::Sqlite> = db.pool.acquire().await.unwrap();
    let lock_tx: sqlx::Transaction<'_, sqlx::Sqlite> =
        lock_conn.begin_with("BEGIN IMMEDIATE").await.unwrap();

    // 2. 短い busy_timeout (50ms) の別プールで TransactionManager を実行する。
    let contender_cfg: V2SqliteConfig = V2SqliteConfig::new(db.db_path())
        .with_busy_timeout(Duration::from_millis(50))
        .with_max_connections(1);
    let contender_pool: SqlitePool = connect_pool(&contender_cfg).await.unwrap();

    let manager: TransactionManager = TransactionManager::new(
        contender_pool,
        clock,
        op_logger.clone(),
        journal,
    );

    // 呼び出し元から古い commit_seq が渡されていても、BEGIN 失敗ログには持ち越さないこと（#12）。
    let stale_ctx: LogContext =
        LogContext::empty().with_commit_seq(CommitSeq::new(999).unwrap());
    let err: CoreError = manager
        .execute_write("ContendedWrite", stale_ctx, |_wtx| {
            Box::pin(async { Ok(WriteAction::Commit(())) })
        })
        .await
        .expect_err("BEGIN IMMEDIATE must fail with SQLITE_BUSY under write lock");

    match err {
        CoreError::Transaction(TransactionError::BeginFailed { sqlite_code, .. }) => {
            let code: SqliteErrorCode = sqlite_code.expect("must preserve SQLite BUSY code");
            assert_eq!(code.primary_code, SqliteErrorCode::SQLITE_BUSY);
        }
        other => panic!("expected TransactionError::BeginFailed(SQLITE_BUSY), got {other:?}"),
    }

    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events.iter().any(|e| {
        e.context.commit_seq.is_none()
            && matches!(
                &e.body,
                LogEvent::TransactionFailed(p)
                    if p.stage == TransactionStage::Begin
                        && p.outcome == TransactionOutcome::NotStarted
                        && p.sqlite_code.map(|c| c.primary_code) == Some(SqliteErrorCode::SQLITE_BUSY)
            )
    }));

    lock_tx.rollback().await.unwrap();
}

/// [T-09] SQLite COMMIT 成功後の commit_observed 同期失敗時に Unknown＋診断ログを出力し、RolledBack と偽らないこと
#[tokio::test]
async fn commit_observed_sync_failure_reports_unknown_and_emits_diagnostic() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

    // 1 回目の sync（transaction.prepared）は成功させ、2 回目の sync（commit_observed）を失敗させる。
    let fault_journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    fault_journal.set_fault(JournalFault::FailSyncOnCall(2));

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        fault_journal,
    )
    .with_diagnostic_sink(diag.clone());

    let err: CoreError = manager
        .execute_write("CommitObservedSyncFail", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('obs_fail_u', 'of_e', 'of_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("commit_observed sync failure must report CommitFailed(Unknown)");

    let failed_tx_id: TransactionId = match err {
        CoreError::Transaction(TransactionError::CommitFailed {
            transaction_id,
            outcome,
            ..
        }) => {
            assert_eq!(outcome, TransactionOutcome::Unknown);
            transaction_id.expect("CommitFailed must preserve transaction_id")
        }
        other => panic!("expected CommitFailed(Unknown), got {other:?}"),
    };

    // DB は既に COMMIT 済みであり、transaction_id が db_transactions と完全一致し照合で Committed になること（#14）。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let committed_tx_id: String =
        sqlx::query_scalar("SELECT transaction_id FROM db_transactions LIMIT 1")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(user_count, 1);
    assert_eq!(committed_tx_id, failed_tx_id.to_string());
    assert_eq!(
        manager
            .reconcile_transaction_outcome(failed_tx_id)
            .await
            .expect("reconcile outcome"),
        TransactionOutcome::Committed
    );

    // OperationLogger に同一 transaction_id の commit_uncertain が記録され、診断チャネルへエラーが出力されていること。
    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionCommitUncertain(p)
            if p.transaction_id == failed_tx_id && p.outcome == TransactionOutcome::Unknown
    )));
    let diag_lines: Vec<String> = diag.snapshot();
    assert!(diag_lines
        .iter()
        .any(|line: &String| line.contains("transaction_commit_observed_sync")));
}

struct FailingOperationLogger;

impl OperationLogger for FailingOperationLogger {
    fn record(&self, _envelope: &EventEnvelope) -> Result<(), JournalError> {
        Err(JournalError::new(
            JournalErrorKind::WriteFailed,
            Some("application.jsonl".to_string()),
            None,
            "simulated application.jsonl disk full",
        ))
    }
}

/// [T-09] OperationLogger（application.jsonl）の書込障害時は診断ログを出しつつ SQLite COMMIT と RecoveryJournal を阻害しないこと
#[tokio::test]
async fn operation_logger_failure_emits_diagnostic_without_aborting_commit() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let failing_op_logger: Arc<FailingOperationLogger> = Arc::new(FailingOperationLogger);
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        failing_op_logger,
        journal,
    )
    .with_diagnostic_sink(diag.clone());

    let res: WriteExecutionResult<()> = manager
        .execute_write("CommitDespiteOpLogFail", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('oplog_fail_u', 'olf_e', 'olf_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect("OperationLogger failure must not abort valid DB commit");

    assert_eq!(res.outcome, TransactionOutcome::Committed);
    assert_eq!(res.commit_seq, Some(CommitSeq::new(1).unwrap()));

    // SQLite にも RecoveryJournal にも正常確定されている。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1);

    let records: Vec<JournalRecord> = JournalReader::new(journal_dir.path())
        .read_all_strict()
        .expect("clean journal");
    assert_eq!(records.len(), 2);

    // 独立診断チャネルに OperationLogger 失敗が記録されている。
    let diag_lines: Vec<String> = diag.snapshot();
    assert!(diag_lines
        .iter()
        .any(|line: &String| line.contains("operation_logger_record")
            && line.contains("application.jsonl")));
}

/// [T-09] record_operation_accepted の RecoveryJournal 同期失敗時に JournalError を返し、診断出力しつつ OperationLogger へ記録しないこと
#[tokio::test]
async fn record_operation_accepted_journal_failure_returns_error_and_emits_diagnostic() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = build_clock();
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

    let fault_journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    fault_journal.set_fault(JournalFault::FailSyncOnCall(1));

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        fault_journal,
    )
    .with_diagnostic_sink(diag.clone());

    let err: CoreError = manager
        .record_operation_accepted(
            &LogContext::empty(),
            OperationAcceptedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
                fingerprint_version: Some(1),
                command_fingerprint: Some("abc".to_string()),
                normalized_command: json!({"quantity": 1}),
            },
        )
        .expect_err("operation.accepted sync failure must fail");

    match err {
        CoreError::Journal(je) => assert_eq!(je.kind, JournalErrorKind::SyncFailed),
        other => panic!("expected Journal(SyncFailed), got {other:?}"),
    }

    assert!(
        op_logger.snapshot().is_empty(),
        "failed operation.accepted must not be recorded as accepted in OperationLogger"
    );
    assert!(diag
        .snapshot()
        .iter()
        .any(|line: &String| line.contains("record_operation_accepted")));
}

/// [T-09] NoChange 終了時のクリーンアップ Rollback 失敗では original = None の RollbackFailed を返すこと（#16）
#[tokio::test]
async fn no_change_cleanup_rollback_failure_reports_none_original_error() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = build_clock();
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let fault_journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let injector: Arc<ScriptedFaultInjector> = Arc::new(ScriptedFaultInjector {
        fail_before_rollback: true,
        fail_before_commit: false,
        fail_after_commit: false,
    });

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        fault_journal,
    )
    .with_fault_injector(injector);

    let err: CoreError = manager
        .execute_write("NoChangeRollbackFail", LogContext::empty(), |_wtx| {
            Box::pin(async move { Ok(WriteAction::NoChange(())) })
        })
        .await
        .expect_err("cleanup rollback failure must return RollbackFailed");

    match err {
        CoreError::Transaction(TransactionError::RollbackFailed {
            original,
            rollback_sqlite_code,
            ..
        }) => {
            assert!(
                original.is_none(),
                "standalone NoChange cleanup rollback failure must not fabricate an original error"
            );
            assert_eq!(
                rollback_sqlite_code.map(|c: SqliteErrorCode| c.primary_code),
                Some(SqliteErrorCode::SQLITE_BUSY)
            );
        }
        other => panic!("expected RollbackFailed(original: None), got {other:?}"),
    }

    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionRollbackFailed(p)
            if p.outcome == TransactionOutcome::RollbackFailed
                && p.original_error_code.is_none()
                && p.original_error.is_none()
    )));
}

/// [T-09] INSERT OR ROLLBACK で SQLite が自動ロールバックした場合でも元の制約違反エラーを返し、接続不整合を破棄して後続書込を継続できること（#15）
#[tokio::test]
async fn insert_or_rollback_returns_original_constraint_error_and_discards_desynced_conn() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();

    // 1 接続プールを使い、接続破棄後にクリーンな新接続で後続トランザクションが通ることを厳密に検証する。
    let single_cfg: V2SqliteConfig = V2SqliteConfig::new(db.db_path()).with_max_connections(1);
    let single_pool: SqlitePool = connect_pool(&single_cfg).await.unwrap();

    let manager: TransactionManager = TransactionManager::new(
        single_pool,
        clock,
        op_logger.clone(),
        journal,
    );

    // 先行ユーザーを 1 件登録しておく。
    manager
        .execute_write("SeedUser", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('dup_user', 'dup_e', 'secret_pw_hash', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect("seed user");

    // 運用ログでは password_hash がマスクされ、RecoveryJournal には復元に不可欠な完全値が残ること（#9）。
    let op_events_json: String = serde_json::to_string(&op_logger.snapshot()).unwrap();
    assert!(!op_events_json.contains("secret_pw_hash"));
    assert!(op_events_json.contains("[REDACTED]"));
    let journal_records: Vec<JournalRecord> = JournalReader::new(journal_dir.path())
        .read_all_strict()
        .expect("read journal");
    let journal_json: String = serde_json::to_string(&journal_records[0].envelope).unwrap();
    assert!(
        journal_json.contains("secret_pw_hash"),
        "RecoveryJournal must keep unredacted DB column values for restoration"
    );

    // INSERT OR ROLLBACK で UNIQUE 違反を起こし、SQLite 側だけ先に自動ロールバックされた状態を発生させる。
    let err: CoreError = manager
        .execute_write("InsertOrRollbackDup", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT OR ROLLBACK INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('dup_user', 'other_e', 'other_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("UNIQUE violation with INSERT OR ROLLBACK must return DbConstraint");

    match err {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Unique),
        other => panic!(
            "must preserve original DbConstraint(Unique) instead of RollbackFailed, got {other:?}"
        ),
    }

    // 破損した 1 接続は破棄され、直後の別トランザクションがクリーンに成功すること。
    let next_res: WriteExecutionResult<()> = manager
        .execute_write("AfterDesyncWrite", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('fresh_user', 'fresh_e', 'fresh_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect("subsequent write after discarding desynced connection must succeed");
    assert_eq!(next_res.outcome, TransactionOutcome::Committed);
}

struct PreparedSignalJournal {
    inner: FileJournalSink,
    prepared_synced: Arc<std::sync::atomic::AtomicBool>,
}

impl v2_core::logging::journal::JournalSink for PreparedSignalJournal {
    fn append_record(
        &self,
        payload_utf8_json: &[u8],
    ) -> Result<v2_core::logging::journal::JournalWriteReceipt, JournalError> {
        self.inner.append_record(payload_utf8_json)
    }

    fn sync(&self) -> Result<(), JournalError> {
        self.inner.sync()?;
        self.prepared_synced
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

/// [T-09] 実際の execute_write の COMMIT 待機中キャンセル時に transaction.commit_uncertain が記録され、
/// reconcile_transaction_outcome で db_transactions と DB 実状態を矛盾なく照合できること（#13）
#[tokio::test]
async fn cancelling_execute_write_during_commit_records_commit_uncertain_and_reconciles_with_db() {
    use std::future::Future;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::{Context, Poll};

    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let prepared_synced: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let journal: Arc<PreparedSignalJournal> = Arc::new(PreparedSignalJournal {
        inner: FileJournalSink::open_default(journal_dir.path()).expect("open journal"),
        prepared_synced: Arc::clone(&prepared_synced),
    });
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();

    // 複数接続 WAL プール（max_connections = 5）上で、キャンセル直後に別接続から
    // reconcile_transaction_outcome を呼んでも BEGIN IMMEDIATE により先行 COMMIT 完了を待って
    // 正確に照合できることを検証する（#13）。
    let multi_pool: SqlitePool = db.pool.clone();
    let manager: TransactionManager = TransactionManager::new(
        multi_pool.clone(),
        clock,
        op_logger.clone(),
        journal,
    );

    // 1 ポーリングずつ進め、transaction.prepared の同期完了直後（raw_tx_to_commit.commit().await の
    // 最初の Poll::Pending）で Future を Drop して COMMIT 待機中キャンセルを実再現する。
    let mut fut = Box::pin(manager.execute_write(
        "CancelDuringCommitAwait",
        LogContext::empty(),
        |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('cancel_commit_await', 'cca_e', 'cca_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(()))
            })
        },
    ));

    let cancelled: bool = std::future::poll_fn(|cx: &mut Context<'_>| {
        match fut.as_mut().poll(cx) {
            Poll::Pending => {
                if prepared_synced.load(Ordering::Acquire) {
                    // transaction.prepared 同期済み・COMMIT 待機中なのでここで中断を返す。
                    Poll::Ready(true)
                } else {
                    Poll::Pending
                }
            }
            Poll::Ready(res) => panic!(
                "expected Poll::Pending during SQLite COMMIT await right after prepared sync, got {res:?}"
            ),
        }
    })
    .await;
    assert!(cancelled);
    // ここで Future を Drop すると CommitUncertainDropGuard が発火し commit_uncertain を記録する。
    drop(fut);

    // RecoveryJournal に prepared -> commit_uncertain が同一 transaction_id で記録されていること。
    let records: Vec<JournalRecord> = JournalReader::new(journal_dir.path())
        .read_all_strict()
        .expect("clean journal after commit cancel");
    let names: Vec<&str> = records
        .iter()
        .map(|r| r.envelope.body.event_name())
        .collect();
    assert_eq!(
        names,
        vec!["transaction.prepared", "transaction.commit_uncertain"]
    );
    let uncertain_tx_id: TransactionId = records[1]
        .envelope
        .context
        .transaction_id
        .expect("commit_uncertain must have transaction_id");
    assert_eq!(
        records[0].envelope.context.transaction_id,
        Some(uncertain_tx_id)
    );

    // OperationLogger にも同一 transaction_id の commit_uncertain が残っていること。
    assert!(op_logger.snapshot().iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionCommitUncertain(p)
            if p.transaction_id == uncertain_tx_id && p.outcome == TransactionOutcome::Unknown
    )));

    // 送信済み SQLite ワーカー処理が完了したあと、reconcile_transaction_outcome の結果が
    // 実際の DB 行有無（users テーブル）と厳密に一致することを検証する。
    let reconciled: TransactionOutcome = manager
        .reconcile_transaction_outcome(uncertain_tx_id)
        .await
        .expect("reconcile cancelled commit");
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&multi_pool)
        .await
        .unwrap();
    match reconciled {
        TransactionOutcome::Committed => assert_eq!(user_count, 1),
        TransactionOutcome::RolledBack => assert_eq!(user_count, 0),
        other => panic!("reconcile_transaction_outcome must return Committed or RolledBack, got {other:?}"),
    }

    // 存在しない transaction_id に対しては RolledBack が返ることも検証する。
    let missing_outcome: TransactionOutcome = manager
        .reconcile_transaction_outcome(TransactionId::new_v4())
        .await
        .expect("reconcile unknown tx");
    assert_eq!(missing_outcome, TransactionOutcome::RolledBack);
}

/// [T-09] 複数接続 WAL で先行書込トランザクションが COMMIT 完了するまで reconcile_transaction_outcome が待機し、
/// 古いスナップショットで RolledBack と誤判定せず Committed を返すこと（#13）
#[tokio::test]
async fn reconcile_waits_for_in_flight_commit_across_multiple_wal_connections() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_clock();
    let ts_str: String = clock.now().to_rfc3339_millis();

    // max_connections = 5 の複数接続プールで競合を再現する。
    let manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger,
        journal,
    ));

    let in_flight_tx_id: TransactionId = TransactionId::new_v4();
    let tx_id_str: String = in_flight_tx_id.to_string();

    // 接続 #1 で BEGIN IMMEDIATE して db_transactions に仮挿入した状態（未 COMMIT・処理中相当）を作る。
    let mut writer_conn: sqlx::pool::PoolConnection<sqlx::Sqlite> =
        db.pool.acquire().await.expect("acquire writer conn");
    let mut writer_tx: sqlx::Transaction<'_, sqlx::Sqlite> = writer_conn
        .begin_with("BEGIN IMMEDIATE")
        .await
        .expect("begin immediate on conn #1");
    let op_id_str: String = v2_core::domain::id::OperationId::new_v4().to_string();
    sqlx::query(
        "INSERT INTO db_transactions (transaction_id, operation_id, operation_name, actor_user_id, created_at) \
         VALUES (?, ?, 'InFlightCommit', NULL, ?)",
    )
    .bind(&tx_id_str)
    .bind(&op_id_str)
    .bind(&ts_str)
    .execute(&mut *writer_tx)
    .await
    .expect("insert db_transactions row");

    // 接続 #1 が COMMIT 完了する前に、別タスク（接続 #2）から reconcile_transaction_outcome を実行する。
    let mgr_clone: Arc<TransactionManager> = Arc::clone(&manager);
    let reconcile_handle: tokio::task::JoinHandle<TransactionOutcome> = tokio::spawn(async move {
        mgr_clone
            .reconcile_transaction_outcome(in_flight_tx_id)
            .await
            .expect("reconcile must succeed after writer commits")
    });

    // 40ms 経過しても、接続 #1 が未確定の間は古い WAL スナップショットで RolledBack を返さず待機していること。
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(
        !reconcile_handle.is_finished(),
        "reconcile_transaction_outcome must wait for in-flight write transaction instead of returning stale RolledBack"
    );

    // 接続 #1 を COMMIT すると、待機していた接続 #2 が即座に Committed を返すこと。
    writer_tx.commit().await.expect("commit writer tx");
    let outcome: TransactionOutcome = reconcile_handle.await.expect("reconcile task join");
    assert_eq!(outcome, TransactionOutcome::Committed);
}
