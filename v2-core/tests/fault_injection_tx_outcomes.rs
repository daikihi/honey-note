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
    CoreError, DbOperationError, ErrorCode, JournalError, JournalErrorKind, SqliteErrorCode,
    TransactionError, TransactionOutcome, TransactionStage,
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
            assert_eq!(original.error_code(), ErrorCode::JournalError);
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
                && p.original_error_code == ErrorCode::JournalError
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

    match err {
        CoreError::Transaction(TransactionError::CommitFailed { outcome, .. }) => {
            assert_eq!(outcome, TransactionOutcome::Unknown);
        }
        other => panic!("expected CommitFailed(Unknown), got {other:?}"),
    }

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

    match err {
        CoreError::Transaction(TransactionError::CommitFailed { outcome, .. }) => {
            assert_eq!(outcome, TransactionOutcome::Unknown);
        }
        other => panic!("expected CommitFailed(Unknown), got {other:?}"),
    }

    // DB には実際に COMMIT されている（照合で db_transactions.transaction_id が確認できる状態）。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let tx_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM db_transactions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1);
    assert_eq!(tx_count, 1);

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

    let err: CoreError = manager
        .execute_write("ContendedWrite", LogContext::empty(), |_wtx| {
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
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionFailed(p)
            if p.stage == TransactionStage::Begin
                && p.outcome == TransactionOutcome::NotStarted
                && p.sqlite_code.map(|c| c.primary_code) == Some(SqliteErrorCode::SQLITE_BUSY)
    )));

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

    match err {
        CoreError::Transaction(TransactionError::CommitFailed { outcome, .. }) => {
            assert_eq!(outcome, TransactionOutcome::Unknown);
        }
        other => panic!("expected CommitFailed(Unknown), got {other:?}"),
    }

    // DB は既に COMMIT 済みであることを確認する。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1);

    // OperationLogger に commit_uncertain が記録され、診断チャネルへエラーが出力されていること。
    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionCommitUncertain(p) if p.outcome == TransactionOutcome::Unknown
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
