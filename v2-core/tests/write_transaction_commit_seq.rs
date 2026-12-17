//! T-07: 共通 `WriteTransaction` / `CommitSeq` / `TransactionManager` の Layer 2 統合テスト。
//!
//! 検証対象:
//! - 単一テーブル書込・複数テーブル参加書込とも `CommitSeq` が 1 増加すること。
//! - 同一トランザクション内の複数変更が `change_index = 0, 1, ...` の順序で収集され、
//!   `db_transactions` 記録自身も含まれること。
//! - Rollback 時に DB・`tx_change_buffer`・`RecoveryJournal` のすべてが未反映であること。
//! - 無変更（`WriteAction::NoChange`）時に `CommitSeq` が進まず Journal 書込も発生しないこと。
//! - 変更発生後の誤った `WriteAction::NoChange` を `DataIntegrityError` として検知・Rollback すること。
//! - `operation.accepted` の事前耐久記録および `replay_mode = 1` 時の通常書込拒否。

mod common;

use common::TestDb;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tempfile::TempDir;
use v2_core::clock::{FixedJstClock, JstDateTime};
use v2_core::domain::id::{CommitSeq, OperationId, RequestId, UserId};
use v2_core::error::{CoreError, DbConstraintKind, ErrorCode, TransactionOutcome};
use v2_core::logging::event::{EventEnvelope, LogEvent, OperationAcceptedPayload};
use v2_core::logging::journal::{FileJournalSink, JournalReader, JournalRecord};
use v2_core::logging::{InMemoryOperationLogger, LogContext};
use v2_core::persistence::{
    connect_pool, DbChangeOp, TransactionManager, V2SqliteConfig, WriteAction,
    WriteExecutionResult, WriteTransaction,
};

fn build_fixed_clock() -> Arc<FixedJstClock> {
    let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 10, 30, 0, 0).unwrap();
    Arc::new(FixedJstClock::new(ts))
}

/// [T-07] 単一テーブル書込および複数テーブル参加書込とも CommitSeq が 1 ずつ進み、change_index 順序と Journal 耐久記録が整合すること
#[tokio::test]
async fn single_and_multi_table_writes_each_advance_commit_seq_by_one_and_order_change_index() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        op_logger.clone(),
        journal.clone(),
    );

    // Tx 1: 単一テーブル（users）への INSERT。
    let ts_str: String = clock.now_rfc3339_millis();
    let tx1_ctx: LogContext = LogContext::empty()
        .with_http_request_id("http-tx1")
        .with_request_id(RequestId::new_v4())
        .with_operation_id(OperationId::new_v4());

    let res1: WriteExecutionResult<i64> = manager
        .execute_write("CreateUser", tx1_ctx, |wtx: &mut WriteTransaction<'_>| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                let user_id: i64 = sqlx::query_scalar(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('tx_u1', 'tx_e1', 'tx_p1', ?, ?) RETURNING id",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .fetch_one(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(user_id))
            })
        })
        .await
        .expect("tx1 must succeed");

    let user_id: i64 = res1.value;
    assert_eq!(res1.commit_seq, Some(CommitSeq::new(1).unwrap()));
    assert_eq!(res1.outcome, TransactionOutcome::Committed);
    assert_eq!(res1.changes.len(), 2);
    assert_eq!(res1.changes[0].change_index, 0);
    assert_eq!(res1.changes[0].table_name, "users");
    assert_eq!(res1.changes[0].op, DbChangeOp::Insert);
    assert_eq!(res1.changes[1].change_index, 1);
    assert_eq!(res1.changes[1].table_name, "db_transactions");
    assert_eq!(res1.changes[1].op, DbChangeOp::Insert);

    // Tx 2: 同一 WriteTransaction 内で複数テーブル（beekeepers / honey_products / honey_product_variants）へ書込。
    // 途中で ensure_commit_seq() を 2 回呼んでも CommitSeq は 1 つだけ採番される。
    let tx2_ctx: LogContext = LogContext::empty()
        .with_http_request_id("http-tx2")
        .with_actor_user_id(UserId::new(user_id).unwrap());

    let res2: WriteExecutionResult<(i64, i64, i64, CommitSeq)> = manager
        .execute_write(
            "CreateProductHierarchy",
            tx2_ctx,
            |wtx: &mut WriteTransaction<'_>| {
                let ts_owned: String = ts_str.clone();
                Box::pin(async move {
                    let seq_first: CommitSeq = wtx.ensure_commit_seq().await?;
                    let seq_second: CommitSeq = wtx.ensure_commit_seq().await?;
                    assert_eq!(seq_first, seq_second);

                    let bk_id: i64 = sqlx::query_scalar(
                        "INSERT INTO beekeepers (owner_user_id, name_jp, created_at, updated_at) \
                         VALUES (?, '信州養蜂園', ?, ?) RETURNING id",
                    )
                    .bind(user_id)
                    .bind(&ts_owned)
                    .bind(&ts_owned)
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                    let prod_id: i64 = sqlx::query_scalar(
                        "INSERT INTO honey_products (owner_user_id, beekeeper_id, name_jp, created_at, updated_at) \
                         VALUES (?, ?, 'アカシア蜜', ?, ?) RETURNING id",
                    )
                    .bind(user_id)
                    .bind(bk_id)
                    .bind(&ts_owned)
                    .bind(&ts_owned)
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                    let var_id: i64 = sqlx::query_scalar(
                        "INSERT INTO honey_product_variants (owner_user_id, product_id, volume_grams, created_at, updated_at) \
                         VALUES (?, ?, 300, ?, ?) RETURNING id",
                    )
                    .bind(user_id)
                    .bind(prod_id)
                    .bind(&ts_owned)
                    .bind(&ts_owned)
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                    Ok(WriteAction::Commit((bk_id, prod_id, var_id, seq_first)))
                })
            },
        )
        .await
        .expect("tx2 must succeed");

    assert_eq!(res2.commit_seq, Some(CommitSeq::new(2).unwrap()));
    assert_eq!(res2.value.3, CommitSeq::new(2).unwrap());
    assert_eq!(res2.outcome, TransactionOutcome::Committed);
    assert_eq!(res2.changes.len(), 4);
    let table_order: Vec<&str> = res2
        .changes
        .iter()
        .map(|c| c.table_name.as_str())
        .collect();
    assert_eq!(
        table_order,
        vec![
            "db_transactions",
            "beekeepers",
            "honey_products",
            "honey_product_variants"
        ]
    );
    let indices: Vec<u32> = res2.changes.iter().map(|c| c.change_index).collect();
    assert_eq!(indices, vec![0, 1, 2, 3]);

    // コミット後に tx_change_buffer は空、tx_runtime_context もクリアされていること。
    let leftover_buf: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(leftover_buf, 0);

    let (active_tx, active_seq): (Option<String>, Option<i64>) = sqlx::query_as(
        "SELECT active_transaction_id, active_commit_seq FROM tx_runtime_context WHERE id = 1",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert!(active_tx.is_none());
    assert!(active_seq.is_none());

    // RecoveryJournal には Tx 1 / Tx 2 それぞれの prepared + commit_observed（計 4 件）が記録されていること。
    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("journal must be clean");
    assert_eq!(records.len(), 4);
    let event_names: Vec<&str> = records
        .iter()
        .map(|r| r.envelope.body.event_name())
        .collect();
    assert_eq!(
        event_names,
        vec![
            "transaction.prepared",
            "transaction.commit_observed",
            "transaction.prepared",
            "transaction.commit_observed",
        ]
    );
}

/// [T-07] トランザクション途中失敗時に明示 Rollback され、DB・変更バッファ・Journal いずれにも未反映となること
#[tokio::test]
async fn rollback_on_constraint_error_leaves_db_buffer_and_journal_untouched() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        op_logger.clone(),
        journal.clone(),
    );

    let err: CoreError = manager
        .execute_write(
            "DuplicateUserInsert",
            LogContext::empty(),
            |wtx: &mut WriteTransaction<'_>| {
                let ts_owned: String = ts_str.clone();
                Box::pin(async move {
                    let _seq: CommitSeq = wtx.ensure_commit_seq().await?;
                    sqlx::query(
                        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                         VALUES ('dup_u', 'dup_e', 'dup_p', ?, ?)",
                    )
                    .bind(&ts_owned)
                    .bind(&ts_owned)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                    // 2 回目で UNIQUE 違反を起こし、1 回目の INSERT と db_transactions を巻き戻させる。
                    sqlx::query(
                        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                         VALUES ('dup_u', 'dup_e2', 'dup_p2', ?, ?)",
                    )
                    .bind(&ts_owned)
                    .bind(&ts_owned)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect_err("duplicate username must fail");

    match err {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Unique),
        other => panic!("expected DbConstraint(Unique), got {other:?}"),
    }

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

    // prepared に到達していないため RecoveryJournal には 0 件。
    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean empty journal");
    assert!(records.is_empty());

    // OperationLogger には rolled_back と failed(DbConstraintError / RolledBack) が記録される。
    let events: Vec<EventEnvelope> = op_logger.snapshot();
    assert!(events
        .iter()
        .any(|e| matches!(&e.body, LogEvent::TransactionRolledBack(p) if p.outcome == TransactionOutcome::RolledBack)));
    assert!(events.iter().any(|e| matches!(
        &e.body,
        LogEvent::TransactionFailed(p)
            if p.error_code == ErrorCode::DbConstraintError
                && p.outcome == TransactionOutcome::RolledBack
    )));
}

/// [T-07] 無変更（WriteAction::NoChange）時に CommitSeq が進まず Journal 書込も発生しないこと
#[tokio::test]
async fn no_change_action_does_not_advance_commit_seq_or_write_journal() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        op_logger.clone(),
        journal.clone(),
    );

    // 1. 通常の Commit で CommitSeq = 1 を確定する。
    let res1: WriteExecutionResult<()> = manager
        .execute_write("InsertFirst", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('noop_u1', 'noop_e1', 'noop_p1', ?, ?)",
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
        .expect("first commit");
    assert_eq!(res1.commit_seq, Some(CommitSeq::new(1).unwrap()));

    // 2. 無変更（NoChange）を実行する。
    let noop_res: WriteExecutionResult<&str> = manager
        .execute_write("ArchiveAlreadyArchived", LogContext::empty(), |_wtx| {
            Box::pin(async { Ok(WriteAction::NoChange("already_archived")) })
        })
        .await
        .expect("no-op must succeed");
    assert_eq!(noop_res.value, "already_archived");
    assert_eq!(noop_res.commit_seq, None);
    assert!(noop_res.changes.is_empty());

    // 3. 次の通常 Commit は CommitSeq = 2 となり、NoChange で連番が消費されていないこと。
    let res3: WriteExecutionResult<()> = manager
        .execute_write("InsertSecond", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('noop_u2', 'noop_e2', 'noop_p2', ?, ?)",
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
        .expect("second commit");
    assert_eq!(res3.commit_seq, Some(CommitSeq::new(2).unwrap()));

    // RecoveryJournal には Tx 1 と Tx 3 のみ（計 4 レコード）が記録されている。
    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean journal");
    assert_eq!(records.len(), 4);
}

/// [T-07] 書き込み実行後に誤って WriteAction::NoChange を返した場合は DataIntegrityError としてロールバックされること
#[tokio::test]
async fn no_change_after_mutation_is_rejected_and_rolled_back() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger,
        journal,
    );

    let err: CoreError = manager
        .execute_write("BuggyNoChange", LogContext::empty(), |wtx| {
            let ts_owned: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('buggy_u', 'buggy_e', 'buggy_p', ?, ?)",
                )
                .bind(&ts_owned)
                .bind(&ts_owned)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::NoChange(()))
            })
        })
        .await
        .expect_err("mutating then returning NoChange must fail");

    assert_eq!(err.error_code(), ErrorCode::DataIntegrityError);

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

/// [T-07] operation.accepted の事前耐久記録と replay_mode = 1 時の通常書き込み拒否を検証すること
#[tokio::test]
async fn records_operation_accepted_and_blocks_normal_writes_during_replay_mode() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger.clone(),
        journal,
    );

    let ctx: LogContext = LogContext::empty()
        .with_request_id(RequestId::new_v4())
        .with_operation_id(OperationId::new_v4());
    manager
        .record_operation_accepted(
            &ctx,
            OperationAcceptedPayload {
                operation_name: "CreateHoneyBottles".to_string(),
                fingerprint_version: Some(1),
                command_fingerprint: Some("deadbeef".to_string()),
                normalized_command: json!({"quantity": 3}),
            },
        )
        .expect("record operation.accepted");

    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean journal");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].envelope.body.event_name(), "operation.accepted");

    // replay_mode = 1 の状態で通常 write を開始するとコールバック実行前に DataIntegrityError で拒否される（#20）。
    sqlx::query("UPDATE tx_runtime_context SET replay_mode = 1 WHERE id = 1")
        .execute(&db.pool)
        .await
        .unwrap();

    let callback_called: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let callback_flag: Arc<AtomicBool> = Arc::clone(&callback_called);
    let err: CoreError = manager
        .execute_write("BlockedDuringReplay", LogContext::empty(), move |_wtx| {
            let flag: Arc<AtomicBool> = Arc::clone(&callback_flag);
            Box::pin(async move {
                flag.store(true, Ordering::SeqCst);
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("normal write must fail when replay_mode = 1");
    assert_eq!(err.error_code(), ErrorCode::DataIntegrityError);
    assert!(
        !callback_called.load(Ordering::SeqCst),
        "callback must NOT be invoked when replay_mode = 1"
    );
}

/// [T-07] コールバック内からの生 SQL COMMIT / ROLLBACK / SAVEPOINT が authorizer で拒否され、仮採番消失も再検証で検知されること（#17/#18）
#[tokio::test]
async fn blocks_direct_tx_control_sql_and_revalidates_provisional_commit_seq() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger,
        journal,
    );

    // 1. コールバック内で生 SQL の COMMIT / ROLLBACK / SAVEPOINT を試みても SQLite authorizer に拒否される。
    let direct_commit_err: CoreError = manager
        .execute_write("AttemptDirectCommit", LogContext::empty(), |wtx| {
            let t: String = ts_str.clone();
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('auth_u1', 'auth_e1', 'auth_p1', ?, ?)",
                )
                .bind(&t)
                .bind(&t)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;

                // SAVEPOINT 拒否を確認。
                let sp_err: sqlx::Error = sqlx::query("SAVEPOINT forbidden_sp")
                    .execute(wtx.conn())
                    .await
                    .expect_err("SAVEPOINT inside callback must be denied");
                assert!(
                    sp_err.to_string().contains("not authorized"),
                    "expected SQLITE_AUTH not authorized, got: {sp_err}"
                );

                // ROLLBACK 拒否を確認。
                let rb_err: sqlx::Error = sqlx::query("ROLLBACK")
                    .execute(wtx.conn())
                    .await
                    .expect_err("ROLLBACK inside callback must be denied");
                assert!(
                    rb_err.to_string().contains("not authorized"),
                    "expected SQLITE_AUTH not authorized, got: {rb_err}"
                );

                // COMMIT 拒否を確認してそのままエラー返却する。
                sqlx::query("COMMIT")
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("direct COMMIT SQL inside callback must fail");
    assert!(direct_commit_err.to_string().contains("not authorized"));

    // 直接 COMMIT は拒否され、ロールバックされたため users は 0 件のまま。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 0);

    // 2. 仮採番した db_transactions 行がトランザクション途中で消された場合、再呼び出し時に DataIntegrityError で中止される（#18）。
    let vanished_err: CoreError = manager
        .execute_write("VanishedCommitSeqRow", LogContext::empty(), |wtx| {
            Box::pin(async move {
                let seq: CommitSeq = wtx.ensure_commit_seq().await?;
                sqlx::query("DELETE FROM db_transactions WHERE commit_seq = ?")
                    .bind(seq.to_db_i64()?)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                // 2 回目の ensure_commit_seq() がキャッシュを盲信せず行消失を検知する。
                let _rechecked: CommitSeq = wtx.ensure_commit_seq().await?;
                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect_err("vanished provisional commit_seq row must fail with DataIntegrityError");
    assert_eq!(vanished_err.error_code(), ErrorCode::DataIntegrityError);
}

/// [T-07] 複数並行タスクの execute_write が BEGIN IMMEDIATE で直列化され、CommitSeq 衝突や tx_change_buffer 混線が起きないこと
#[tokio::test]
async fn concurrent_write_transactions_serialize_commit_seq_without_buffer_contamination() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger,
        journal,
    ));

    let mut handles: Vec<tokio::task::JoinHandle<WriteExecutionResult<String>>> = Vec::new();
    for worker_idx in 0..4usize {
        let mgr: Arc<TransactionManager> = Arc::clone(&manager);
        let ts_owned: String = ts_str.clone();
        let handle: tokio::task::JoinHandle<WriteExecutionResult<String>> =
            tokio::spawn(async move {
                let uname: String = format!("conc_user_{worker_idx}");
                let email: String = format!("conc_email_{worker_idx}");
                let pass: String = format!("conc_pass_{worker_idx}");
                mgr.execute_write(
                    format!("ConcurrentInsert-{worker_idx}"),
                    LogContext::empty(),
                    move |wtx: &mut WriteTransaction<'_>| {
                        let u: String = uname.clone();
                        let e: String = email.clone();
                        let p: String = pass.clone();
                        let t: String = ts_owned.clone();
                        Box::pin(async move {
                            sqlx::query(
                                "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                                 VALUES (?, ?, ?, ?, ?)",
                            )
                            .bind(&u)
                            .bind(&e)
                            .bind(&p)
                            .bind(&t)
                            .bind(&t)
                            .execute(wtx.conn())
                            .await
                            .map_err(CoreError::from_sqlx)?;
                            Ok(WriteAction::Commit(u))
                        })
                    },
                )
                .await
                .expect("concurrent execute_write must succeed under busy_timeout")
            });
        handles.push(handle);
    }

    let mut commit_seqs: Vec<u64> = Vec::new();
    for handle in handles {
        let res: WriteExecutionResult<String> = handle.await.expect("task must not panic");
        assert_eq!(res.outcome, TransactionOutcome::Committed);
        // 各トランザクションは自身の users INSERT + db_transactions INSERT のちょうど 2 件のみ含む。
        assert_eq!(
            res.changes.len(),
            2,
            "tx_change_buffer must not leak changes across concurrent transactions"
        );
        let seq: CommitSeq = res.commit_seq.expect("must have CommitSeq");
        commit_seqs.push(seq.as_u64());
    }
    commit_seqs.sort_unstable();
    assert_eq!(commit_seqs, vec![1, 2, 3, 4]);

    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean concurrent journal");
    assert_eq!(records.len(), 8);
}

/// [T-07] UPDATE および DELETE の before/after 全カラム JSON が TransactionManager 経由で Journal まで完全往復すること
#[tokio::test]
async fn update_and_delete_capture_full_before_after_and_round_trip_through_journal() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger,
        journal,
    );

    // 1. ユーザーを作成（CommitSeq = 1）。
    let inserted: WriteExecutionResult<i64> = manager
        .execute_write("InsertTarget", LogContext::empty(), |wtx| {
            let t: String = ts_str.clone();
            Box::pin(async move {
                let id: i64 = sqlx::query_scalar(
                    "INSERT INTO users (username, email_hash, password_hash, display_name, created_at, updated_at) \
                     VALUES ('ud_user', 'ud_e', 'ud_p', '初期名', ?, ?) RETURNING id",
                )
                .bind(&t)
                .bind(&t)
                .fetch_one(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;
                Ok(WriteAction::Commit(id))
            })
        })
        .await
        .expect("insert user");
    let uid: i64 = inserted.value;

    // 2. 同一トランザクションで UPDATE（表示名変更）→ DELETE を行い、before/after が完全捕捉されることを確認。
    let upd_del: WriteExecutionResult<()> = manager
        .execute_write("UpdateThenDeleteUser", LogContext::empty(), |wtx| {
            Box::pin(async move {
                sqlx::query("UPDATE users SET display_name = '更新名' WHERE id = ?")
                    .bind(uid)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                sqlx::query("DELETE FROM users WHERE id = ?")
                    .bind(uid)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                Ok(WriteAction::Commit(()))
            })
        })
        .await
        .expect("update and delete user");

    assert_eq!(upd_del.commit_seq, Some(CommitSeq::new(2).unwrap()));
    assert_eq!(upd_del.changes.len(), 3);
    // change 0: UPDATE
    assert_eq!(upd_del.changes[0].op, DbChangeOp::Update);
    assert_eq!(
        upd_del.changes[0].before.as_ref().unwrap()["display_name"],
        "初期名"
    );
    assert_eq!(
        upd_del.changes[0].after.as_ref().unwrap()["display_name"],
        "更新名"
    );
    // change 1: DELETE
    assert_eq!(upd_del.changes[1].op, DbChangeOp::Delete);
    assert_eq!(
        upd_del.changes[1].before.as_ref().unwrap()["display_name"],
        "更新名"
    );
    assert!(upd_del.changes[1].after.is_none());
    // change 2: db_transactions INSERT
    assert_eq!(upd_del.changes[2].table_name, "db_transactions");
    assert_eq!(upd_del.changes[2].op, DbChangeOp::Insert);

    // RecoveryJournal へ永続化された transaction.prepared からも同じ UPDATE / DELETE が復元できること。
    let reader: JournalReader = JournalReader::new(journal_dir.path());
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("clean journal");
    let tx2_prepared: &JournalRecord = &records[2];
    match &tx2_prepared.envelope.body {
        LogEvent::TransactionPrepared(p) => {
            assert_eq!(p.changes, upd_del.changes);
        }
        other => panic!("expected TransactionPrepared, got {other:?}"),
    }
}

/// [T-07] 開始時の tx_change_buffer 残留行および ensure_commit_seq() 後の誤った NoChange を DataIntegrityError で拒否すること
#[tokio::test]
async fn rejects_dirty_change_buffer_at_start_and_no_change_after_ensure_commit_seq() {
    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();

    let manager: TransactionManager = TransactionManager::new(
        db.pool.clone(),
        clock,
        op_logger,
        journal,
    );

    // 1. ensure_commit_seq() だけ呼んで NoChange を返すと DataIntegrityError になり db_transactions も巻き戻る。
    let seq_noop_err: CoreError = manager
        .execute_write("SeqThenNoChange", LogContext::empty(), |wtx| {
            Box::pin(async move {
                let _seq: CommitSeq = wtx.ensure_commit_seq().await?;
                Ok(WriteAction::NoChange(()))
            })
        })
        .await
        .expect_err("NoChange after ensure_commit_seq must fail");
    assert_eq!(seq_noop_err.error_code(), ErrorCode::DataIntegrityError);

    let tx_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM db_transactions")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(tx_rows, 0);

    // 2. 事前に tx_change_buffer へ異常な残留行を挿入しておくと、通常 write 開始時に DataIntegrityError で拒否される。
    sqlx::query(
        "INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json) \
         VALUES ('users', 'INSERT', '{\"id\":999}', NULL, '{\"id\":999}')",
    )
    .execute(&db.pool)
    .await
    .unwrap();

    let dirty_err: CoreError = manager
        .execute_write("DirtyBufferStart", LogContext::empty(), |_wtx| {
            Box::pin(async { Ok(WriteAction::Commit(())) })
        })
        .await
        .expect_err("dirty tx_change_buffer at start must fail");
    assert_eq!(dirty_err.error_code(), ErrorCode::DataIntegrityError);
}

/// SQLx の SQLite ワーカースレッドをタイミング非依存で物理的に一時停止・再開するためのテスト用同期ゲート。
struct WorkerPauseGate {
    entered_tx: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
    release_rx: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

/// テストが途中でパニックしても SQLx ワーカースレッドをデッドロックさせないための解放ガード。
struct WorkerReleaseGuard(Option<std::sync::mpsc::Sender<()>>);

impl WorkerReleaseGuard {
    fn release(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for WorkerReleaseGuard {
    fn drop(&mut self) {
        self.release();
    }
}

unsafe extern "C" fn test_block_sqlite_fn(
    ctx: *mut libsqlite3_sys::sqlite3_context,
    _argc: std::ffi::c_int,
    _argv: *mut *mut libsqlite3_sys::sqlite3_value,
) {
    let user_data: *mut std::ffi::c_void = unsafe { libsqlite3_sys::sqlite3_user_data(ctx) };
    let gate: &WorkerPauseGate = unsafe { &*(user_data as *const WorkerPauseGate) };

    if let Some(tx) = gate
        .entered_tx
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    {
        let _ = tx.send(());
    }
    if let Some(rx) = gate
        .release_rx
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(10));
    }

    unsafe {
        libsqlite3_sys::sqlite3_result_int(ctx, 1);
    }
}

unsafe extern "C" fn drop_worker_pause_gate(user_data: *mut std::ffi::c_void) {
    if !user_data.is_null() {
        unsafe {
            drop(Arc::from_raw(user_data as *const WorkerPauseGate));
        }
    }
}

/// 指定の SQLite 接続へテスト専用関数 `test_block()` を登録し、停止通知 `Receiver` と再開ガードを返す。
async fn register_test_block_function(
    conn: &mut sqlx::SqliteConnection,
) -> (std::sync::mpsc::Receiver<()>, WorkerReleaseGuard) {
    let (entered_tx, entered_rx): (
        std::sync::mpsc::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    ) = std::sync::mpsc::channel();
    let (release_tx, release_rx): (
        std::sync::mpsc::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    ) = std::sync::mpsc::channel();

    let gate: Arc<WorkerPauseGate> = Arc::new(WorkerPauseGate {
        entered_tx: std::sync::Mutex::new(Some(entered_tx)),
        release_rx: std::sync::Mutex::new(Some(release_rx)),
    });
    let fn_name: std::ffi::CString = std::ffi::CString::new("test_block").expect("cstr");
    let raw_gate: *mut std::ffi::c_void = Arc::into_raw(gate) as *mut std::ffi::c_void;

    let mut locked = conn.lock_handle().await.expect("lock sqlite handle");
    let rc: std::ffi::c_int = unsafe {
        libsqlite3_sys::sqlite3_create_function_v2(
            locked.as_raw_handle().as_ptr(),
            fn_name.as_ptr(),
            0,
            libsqlite3_sys::SQLITE_UTF8,
            raw_gate,
            Some(test_block_sqlite_fn),
            None,
            None,
            Some(drop_worker_pause_gate),
        )
    };
    if rc != libsqlite3_sys::SQLITE_OK {
        unsafe {
            drop_worker_pause_gate(raw_gate);
        }
        panic!("sqlite3_create_function_v2 failed with rc={rc}");
    }

    (entered_rx, WorkerReleaseGuard(Some(release_tx)))
}

/// `SELECT test_block()` で SQLx ワーカースレッドを物理的に停止させたこと（`entered_rx` 受信）を
/// 確認した直後に、独立した単一文 `"COMMIT"` を FIFO キューへ積んで未実行のまま Future を Drop する。
async fn enqueue_blocked_worker_then_independent_commit_unexecuted(
    conn: &mut sqlx::SqliteConnection,
    entered_rx: std::sync::mpsc::Receiver<()>,
) {
    use std::future::Future;
    use std::task::{Context, Poll};

    // 1. SELECT test_block() を 1 ポール送信し、SQLx ワーカー OS スレッドが test_block() 内に
    //    入って停止したことをチャネル受信で決定的に確認してから Future を Drop する。
    let mut block_fut = Box::pin(sqlx::Executor::execute(&mut *conn, "SELECT test_block()"));
    let block_enqueued: bool = std::future::poll_fn(|cx: &mut Context<'_>| {
        match block_fut.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(true),
            Poll::Ready(res) => {
                panic!("test_block() must block SQLx worker after first poll, got {res:?}")
            }
        }
    })
    .await;
    assert!(block_enqueued);
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("SQLx worker must enter test_block() barrier");
    drop(block_fut);

    // 2. ワーカーが test_block() で物理停止している間に、独立した単一コマンド "COMMIT" を FIFO キューへ積む。
    //    ワーカー停止中のため "COMMIT" は確実に未実行（Poll::Pending）であり、再開後に必ず次コマンドとして処理される。
    let mut commit_fut = Box::pin(sqlx::Executor::execute(&mut *conn, "COMMIT"));
    let commit_enqueued: bool = std::future::poll_fn(|cx: &mut Context<'_>| {
        match commit_fut.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(true),
            Poll::Ready(res) => panic!(
                "independent COMMIT must remain queued (Poll::Pending) while worker is paused, got {res:?}"
            ),
        }
    })
    .await;
    assert!(commit_enqueued);
    drop(commit_fut);
}

/// [T-07] ワーカーをバリア停止した状態で独立した直接 COMMIT を送信済み・未実行にし、
/// execute_write Future をキャンセル後にワーカーを再開しても降格 authorizer が COMMIT を拒否し
/// SQLx の ROLLBACK 後に接続が正常再利用できること（#17）
#[tokio::test]
async fn blocks_queued_direct_commit_even_when_execute_write_future_is_cancelled() {
    use sqlx::SqlitePool;
    use std::future::Future;
    use std::task::{Context, Poll};

    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    // 同一接続の再利用・after_release 解除まで厳密に検証するため 1 接続プールを使用する。
    let single_cfg: V2SqliteConfig = V2SqliteConfig::new(db.db_path()).with_max_connections(1);
    let single_pool: SqlitePool = connect_pool(&single_cfg).await.expect("connect pool");

    // 1 接続プールの接続へテスト専用バリア関数 test_block() を事前登録する。
    let (entered_rx, mut release_guard): (std::sync::mpsc::Receiver<()>, WorkerReleaseGuard) = {
        let mut setup_conn = single_pool.acquire().await.expect("acquire setup conn");
        register_test_block_function(&mut setup_conn).await
    };

    let manager: TransactionManager = TransactionManager::new(
        single_pool.clone(),
        clock,
        op_logger,
        journal,
    );

    let commit_enqueued: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let commit_flag: Arc<AtomicBool> = Arc::clone(&commit_enqueued);

    // INSERT 完了後にワーカーを test_block() で物理停止 → 独立 "COMMIT" をキューへ積んで待機に入り、
    // 外側のポーラが即座に execute_write Future をキャンセル（Drop）してからワーカーを再開する。
    let mut pinned = Box::pin(manager.execute_write(
        "CancelledDirectCommit",
        LogContext::empty(),
        move |wtx| {
            let t: String = ts_str.clone();
            let flag: Arc<AtomicBool> = Arc::clone(&commit_flag);
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('cancel_commit_u', 'cc_e', 'cc_p', ?, ?)",
                )
                .bind(&t)
                .bind(&t)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;

                enqueue_blocked_worker_then_independent_commit_unexecuted(wtx.conn(), entered_rx)
                    .await;
                flag.store(true, Ordering::Release);
                std::future::pending::<()>().await;

                Ok(WriteAction::Commit(()))
            })
        },
    ));

    let cancelled: bool = std::future::poll_fn(|cx: &mut Context<'_>| {
        match pinned.as_mut().poll(cx) {
            Poll::Pending => {
                if commit_enqueued.load(Ordering::Acquire) {
                    Poll::Ready(true)
                } else {
                    Poll::Pending
                }
            }
            Poll::Ready(res) => {
                panic!("expected Poll::Pending after enqueueing independent COMMIT, got {res:?}")
            }
        }
    })
    .await;
    assert!(cancelled);

    // 1. ワーカー停止中・独立 COMMIT 未実行のまま execute_write Future を Drop する。
    drop(pinned);
    // 2. Drop 完了（降格済み）の後にワーカーを再開し、独立 COMMIT を実行させる。
    release_guard.release();

    // 同じ 1 接続プールの接続を取得できれば、ワーカー上の test_block・独立 COMMIT 拒否・
    // SQLx ROLLBACK・after_release による authorizer 解除まですべて完了している。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&single_pool)
        .await
        .expect("query after cancelled direct commit");
    assert_eq!(
        user_count, 0,
        "queued independent direct COMMIT must NOT commit after execute_write future cancellation"
    );

    // after_release で authorizer が完全解除されているため、通常の pool.begin() -> commit() も成功すること。
    let mut raw_tx: sqlx::Transaction<'_, sqlx::Sqlite> =
        single_pool.begin().await.expect("begin after release");
    sqlx::query("SELECT 1")
        .execute(&mut *raw_tx)
        .await
        .expect("select in raw tx");
    raw_tx
        .commit()
        .await
        .expect("raw commit on recycled connection must succeed after after_release");
}

/// [T-07] ワーカーをバリア停止した状態でコールバック内部から独立した COMMIT を送信・キャンセルして Err で戻り、
/// clear().await が lock_handle().await で待機中にワーカーを再開しても保留中 COMMIT を拒否し、
/// ロールバック後に接続再利用できること（#17）
#[tokio::test]
async fn blocks_queued_direct_commit_when_callback_internally_cancels_sql_future_and_returns_error() {
    use sqlx::SqlitePool;
    use std::future::Future;
    use std::task::{Context, Poll};
    use v2_core::error::DbOperationError;

    let db: TestDb = TestDb::new().await;
    let journal_dir: TempDir = TempDir::new().expect("journal temp dir");
    let journal: Arc<FileJournalSink> =
        Arc::new(FileJournalSink::open_default(journal_dir.path()).expect("open journal"));
    let op_logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let clock: Arc<FixedJstClock> = build_fixed_clock();
    let ts_str: String = clock.now_rfc3339_millis();

    let single_cfg: V2SqliteConfig = V2SqliteConfig::new(db.db_path()).with_max_connections(1);
    let single_pool: SqlitePool = connect_pool(&single_cfg).await.expect("connect pool");

    let (entered_rx, mut release_guard): (std::sync::mpsc::Receiver<()>, WorkerReleaseGuard) = {
        let mut setup_conn = single_pool.acquire().await.expect("acquire setup conn");
        register_test_block_function(&mut setup_conn).await
    };

    let manager: TransactionManager = TransactionManager::new(
        single_pool.clone(),
        clock,
        op_logger,
        journal,
    );

    let callback_returned: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let returned_flag: Arc<AtomicBool> = Arc::clone(&callback_returned);

    let mut pinned = Box::pin(manager.execute_write(
        "InnerCancelDirectCommit",
        LogContext::empty(),
        move |wtx| {
            let t: String = ts_str.clone();
            let flag: Arc<AtomicBool> = Arc::clone(&returned_flag);
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
                     VALUES ('inner_cancel_u', 'ic_e', 'ic_p', ?, ?)",
                )
                .bind(&t)
                .bind(&t)
                .execute(wtx.conn())
                .await
                .map_err(CoreError::from_sqlx)?;

                // ワーカーを物理停止した状態で独立 "COMMIT" をキューへ積み、未実行のままキャンセルして Err で戻る。
                enqueue_blocked_worker_then_independent_commit_unexecuted(wtx.conn(), entered_rx)
                    .await;
                flag.store(true, Ordering::Release);
                Err::<WriteAction<()>, CoreError>(CoreError::DbOperation(DbOperationError {
                    sqlite_code: None,
                    is_busy: false,
                    message: "callback internally cancelled independent COMMIT".to_string(),
                }))
            })
        },
    ));

    // 1. コールバックが Err を返し、TransactionManager が auth_guard.clear().await（lock_handle().await）
    //    に突入して Poll::Pending で停止した状態まで決定的に進める。
    let waiting_in_clear: bool = std::future::poll_fn(|cx: &mut Context<'_>| {
        match pinned.as_mut().poll(cx) {
            Poll::Pending => {
                if callback_returned.load(Ordering::Acquire) {
                    Poll::Ready(true)
                } else {
                    Poll::Pending
                }
            }
            Poll::Ready(res) => {
                panic!("expected execute_write to wait inside clear().await while worker is paused, got {res:?}")
            }
        }
    })
    .await;
    assert!(waiting_in_clear);

    // 2. clear().await 待機中（ワーカー停止中・独立 COMMIT 未実行）の時点でワーカーを再開する。
    release_guard.release();

    let err: CoreError = pinned
        .await
        .expect_err("inner-cancelled callback must fail and roll back");

    assert!(
        err.to_string()
            .contains("callback internally cancelled independent COMMIT"),
        "expected inner-cancel error to propagate directly, got {err:?}"
    );

    // 保留中だった独立 COMMIT は拒否され、TransactionManager による ROLLBACK 後に 0 件であること。
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&single_pool)
        .await
        .expect("count users after inner cancel");
    assert_eq!(
        user_count, 0,
        "queued independent direct COMMIT must NOT commit when callback internally cancels SQL future"
    );

    // 同一接続が正常にクリーンアップ・再利用できること。
    let mut raw_tx: sqlx::Transaction<'_, sqlx::Sqlite> =
        single_pool.begin().await.expect("begin after inner cancel");
    sqlx::query("SELECT 1")
        .execute(&mut *raw_tx)
        .await
        .expect("select on recycled conn");
    raw_tx
        .commit()
        .await
        .expect("raw commit on recycled conn must succeed");
}

trait ClockExt {
    fn now_rfc3339_millis(&self) -> String;
}

impl ClockExt for FixedJstClock {
    fn now_rfc3339_millis(&self) -> String {
        use v2_core::clock::Clock;
        self.now().to_rfc3339_millis()
    }
}
