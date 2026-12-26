//! ボトル状態遷移・任意管理番号一意性ユースケース統合テスト（T-06 / T-14）。

mod common;

use common::fake_clock::default_test_clock;
use common::fault_journal::FaultJournalSink;
use common::TestDb;
use std::num::NonZeroU32;
use std::sync::Arc;
use v2_core::clock::FixedJstClock;
use v2_core::domain::command::{
    ArchiveBottleCommand, CreateHoneyBottlesCommand, CreateProductCommand, CreateVariantCommand,
    RestoreBottleCommand, UpdateBottleManagementNumberCommand,
};
use v2_core::domain::entity::{BottleStatus, PurchaseInfo};
use v2_core::domain::id::{HoneyBottleId, RequestId, UserId};
use v2_core::domain::values::{HoneyProductName, UserManagementNumber};
use v2_core::error::{CoreError, ErrorCode};
use v2_core::logging::{InMemoryOperationLogger, LogContext};
use v2_core::persistence::{TransactionManager, WriteAction, WriteTransaction};
use v2_core::use_case::{
    execute_archive_bottle, execute_create_honey_bottles, execute_create_product,
    execute_create_variant, execute_restore_bottle, execute_update_bottle_management_number,
    BottleStateTransitionOutput, CreateHoneyBottlesOutput, CreateProductOutput,
    CreateVariantOutput,
};

async fn create_user_and_bottles(
    tx_manager: &Arc<TransactionManager>,
    user_id: i64,
    username: &str,
    qty: u32,
) -> (UserId, Vec<HoneyBottleId>) {
    let ts: String = "2026-12-22T00:00:00.000+09:00".to_string();
    let uname: String = username.to_string();
    let email_hash: String = format!("email-{username}");
    tx_manager
        .execute_write(
            "TestSeedUser",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO users (id, username, email_hash, password_hash, display_name, created_at, updated_at, terminated_at) \
                         VALUES (?, ?, ?, ?, NULL, ?, ?, NULL)",
                    )
                    .bind(user_id)
                    .bind(&uname)
                    .bind(&email_hash)
                    .bind("bcrypt-hash")
                    .bind(&ts)
                    .bind(&ts)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("insert user");

    let actor: UserId = UserId::new(user_id).expect("user id");
    let product: CreateProductOutput = execute_create_product(
        Arc::clone(tx_manager),
        actor,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("アカシア").expect("name"),
            None,
            None,
            None,
            None,
            None,
            None,
            Vec::new(),
            None,
        ),
    )
    .await
    .expect("product");
    let variant: CreateVariantOutput = execute_create_variant(
        Arc::clone(tx_manager),
        actor,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("variant");
    let out: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(tx_manager),
        actor,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            variant.variant.id(),
            NonZeroU32::new(qty).expect("non-zero qty"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("bottles");
    let ids: Vec<HoneyBottleId> = out.bottles.into_iter().map(|b| b.id).collect();
    (actor, ids)
}

/// Archive/Restore の無変更冪等時に updated_at・CommitSeq・RecoveryJournal が一切進まず、Archived 中は編集拒否されること
#[tokio::test]
async fn archive_and_restore_are_idempotent_no_change_and_block_archived_edits() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        logger,
        journal.clone(),
    ));

    let (alice, bottles): (UserId, Vec<HoneyBottleId>) =
        create_user_and_bottles(&tx_manager, 1, "alice", 1).await;
    let bottle_id: HoneyBottleId = bottles[0];

    // Active への Restore は無変更冪等（CommitSeq・Journal 不変）。
    clock.advance_seconds(60);
    let synced_before: usize = journal.synced_record_count();
    let noop_restore: BottleStateTransitionOutput = execute_restore_bottle(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        RestoreBottleCommand::new(bottle_id),
    )
    .await
    .expect("noop restore");
    assert!(!noop_restore.changed);
    assert!(noop_restore.commit_seq.is_none());
    assert_eq!(journal.synced_record_count(), synced_before);
    let initial_updated_at = noop_restore.bottle.updated_at();

    // Active -> Archived
    clock.advance_seconds(60);
    let archived: BottleStateTransitionOutput = execute_archive_bottle(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        ArchiveBottleCommand::new(bottle_id),
    )
    .await
    .expect("archive");
    assert!(archived.changed);
    assert!(archived.commit_seq.is_some());
    assert_eq!(archived.bottle.status(), BottleStatus::Archived);
    assert!(archived.bottle.updated_at() > initial_updated_at);

    // Archived への再 Archive は無変更冪等（updated_at・CommitSeq・Journal 不変）。
    let synced_after_archive: usize = journal.synced_record_count();
    clock.advance_seconds(60);
    let noop_archive: BottleStateTransitionOutput = execute_archive_bottle(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        ArchiveBottleCommand::new(bottle_id),
    )
    .await
    .expect("noop archive");
    assert!(!noop_archive.changed);
    assert!(noop_archive.commit_seq.is_none());
    assert_eq!(noop_archive.bottle.updated_at(), archived.bottle.updated_at());
    assert_eq!(journal.synced_record_count(), synced_after_archive);

    // Archived ボトルへの管理番号更新は ConflictError(ARCHIVED_BOTTLE_IMMUTABLE)。
    let edit_err: CoreError = execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(
            bottle_id,
            Some(UserManagementNumber::from_input("A-01").expect("mgmt")),
        ),
    )
    .await
    .expect_err("archived bottle must reject edit");
    assert_eq!(edit_err.error_code(), ErrorCode::ConflictError);
    match edit_err {
        CoreError::Conflict(c) => assert_eq!(c.code, "ARCHIVED_BOTTLE_IMMUTABLE"),
        other => panic!("expected ConflictError, got {other:?}"),
    }

    // Restore 後は編集可能。
    clock.advance_seconds(60);
    let restored: BottleStateTransitionOutput = execute_restore_bottle(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        RestoreBottleCommand::new(bottle_id),
    )
    .await
    .expect("restore");
    assert!(restored.changed);
    assert_eq!(restored.bottle.status(), BottleStatus::Active);

    clock.advance_seconds(60);
    let updated: BottleStateTransitionOutput = execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(
            bottle_id,
            Some(UserManagementNumber::from_input("A-01").expect("mgmt")),
        ),
    )
    .await
    .expect("update after restore");
    assert!(updated.changed);
    assert_eq!(
        updated
            .bottle
            .user_management_number()
            .expect("mgmt set")
            .as_str(),
        "A-01"
    );
}

/// user_management_number の同一ユーザー重複拒否・大文字小文字区別・別ユーザー同名許容・複数 NULL 許容を検証すること
#[tokio::test]
async fn enforces_user_management_number_uniqueness_case_sensitivity_and_multiple_nulls() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        logger,
        journal,
    ));

    let (alice, alice_bottles): (UserId, Vec<HoneyBottleId>) =
        create_user_and_bottles(&tx_manager, 1, "alice", 3).await;
    let (bob, bob_bottles): (UserId, Vec<HoneyBottleId>) =
        create_user_and_bottles(&tx_manager, 2, "bob", 1).await;

    // 初期状態では 3 本すべて NULL（複数 NULL 許容済み）。
    clock.advance_seconds(10);
    execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(
            alice_bottles[0],
            Some(UserManagementNumber::from_input("M-01").expect("M-01")),
        ),
    )
    .await
    .expect("set M-01 on bottle 0");

    // 同一ユーザーで同じ "M-01" は ConflictError(DUPLICATE_USER_MANAGEMENT_NUMBER)。
    clock.advance_seconds(10);
    let dup_err: CoreError = execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(
            alice_bottles[1],
            Some(UserManagementNumber::from_input("M-01").expect("dup M-01")),
        ),
    )
    .await
    .expect_err("duplicate management number must fail");
    assert_eq!(dup_err.error_code(), ErrorCode::ConflictError);
    match dup_err {
        CoreError::Conflict(c) => assert_eq!(c.code, "DUPLICATE_USER_MANAGEMENT_NUMBER"),
        other => panic!("expected ConflictError, got {other:?}"),
    }

    // 大文字/小文字を区別するため "m-01" は同一ユーザーでも許容される。
    clock.advance_seconds(10);
    execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(
            alice_bottles[1],
            Some(UserManagementNumber::from_input("m-01").expect("m-01")),
        ),
    )
    .await
    .expect("lowercase m-01 allowed");

    // 別ユーザー（bob）は同じ "M-01" を設定できる。
    clock.advance_seconds(10);
    execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        bob,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(
            bob_bottles[0],
            Some(UserManagementNumber::from_input("M-01").expect("bob M-01")),
        ),
    )
    .await
    .expect("other user can use same management number");

    // NULL へクリアして複数 NULL 状態へ戻せる。
    clock.advance_seconds(10);
    let cleared: BottleStateTransitionOutput = execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(alice_bottles[0], None),
    )
    .await
    .expect("clear to NULL");
    assert!(cleared.bottle.user_management_number().is_none());
}

/// 並行実行でロック待機中に他トランザクションが時刻を進めてボトル更新しても、
/// ロック取得後に時刻を採取するため Archive / Restore / 管理番号更新が TIMESTAMP_REGRESSION で失敗しないこと
#[tokio::test]
async fn succeeds_when_lock_wait_reverses_initial_timestamp_order_for_archive_restore_and_management_number(
) {
    use std::sync::Mutex;
    use tokio::sync::oneshot;
    use tokio::time::{timeout, Duration};
    use v2_core::clock::{Clock, JstDateTime};
    use v2_core::error::JournalError;
    use v2_core::logging::{EventEnvelope, LogEvent, OperationLogger};

    /// `OperationStarted` 記録を検知して発生時刻を通知するテスト専用ロガー。
    struct NotifyingOperationLogger {
        inner: InMemoryOperationLogger,
        waiter: Mutex<Option<(String, oneshot::Sender<JstDateTime>)>>,
    }

    impl NotifyingOperationLogger {
        fn new() -> Self {
            Self {
                inner: InMemoryOperationLogger::new(),
                waiter: Mutex::new(None),
            }
        }

        fn arm(&self, expected_operation: &str) -> oneshot::Receiver<JstDateTime> {
            let (tx, rx): (oneshot::Sender<JstDateTime>, oneshot::Receiver<JstDateTime>) =
                oneshot::channel();
            let mut guard = self
                .waiter
                .lock()
                .expect("notifying logger waiter lock poisoned");
            *guard = Some((expected_operation.to_string(), tx));
            rx
        }
    }

    impl OperationLogger for NotifyingOperationLogger {
        fn record(&self, envelope: &EventEnvelope) -> Result<(), JournalError> {
            self.inner.record(envelope)?;
            if let LogEvent::OperationStarted(payload) = &envelope.body {
                let mut guard = self
                    .waiter
                    .lock()
                    .expect("notifying logger waiter lock poisoned");
                if let Some((expected, _)) = guard.as_ref() {
                    if payload.operation_name == *expected {
                        if let Some((_, tx)) = guard.take() {
                            let _ = tx.send(envelope.timestamp);
                        }
                    }
                }
            }
            Ok(())
        }
    }

    /// プール上の貸出中 SQLite 接続数が `expected_active` に到達するまで待機する。
    /// `TransactionManager::execute_write` が `pool.acquire()` を通過し
    /// `BEGIN IMMEDIATE` 待機へ入ったことを、固定 `sleep` に頼らず決定的に確認する。
    async fn wait_for_active_connections(pool: &sqlx::SqlitePool, expected_active: usize) {
        timeout(Duration::from_secs(5), async {
            loop {
                let size: usize = pool.size() as usize;
                let idle: usize = pool.num_idle();
                if size.saturating_sub(idle) >= expected_active {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("target write task did not acquire its pooled SQLite connection in time");
    }

    /// 先行して `BEGIN IMMEDIATE` ロックを保持し、解放合図を受けて現在時刻で `updated_at` を進めるヘルパー。
    fn spawn_lock_holder(
        tx_manager: Arc<TransactionManager>,
        clock: Arc<FixedJstClock>,
        bottle_id: HoneyBottleId,
        op_name: &'static str,
    ) -> (
        oneshot::Receiver<()>,
        oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let (locked_tx, locked_rx): (oneshot::Sender<()>, oneshot::Receiver<()>) =
            oneshot::channel();
        let (proceed_tx, proceed_rx): (oneshot::Sender<()>, oneshot::Receiver<()>) =
            oneshot::channel();
        let handle: tokio::task::JoinHandle<()> = tokio::spawn(async move {
            tx_manager
                .execute_write(
                    op_name,
                    LogContext::empty(),
                    move |wtx: &mut WriteTransaction<'_>| {
                        Box::pin(async move {
                            let _ = locked_tx.send(());
                            let _ = proceed_rx.await;
                            let advanced: String = clock.now().to_rfc3339_millis();
                            sqlx::query("UPDATE honey_bottles SET updated_at = ? WHERE id = ?")
                                .bind(&advanced)
                                .bind(bottle_id.as_i64())
                                .execute(wtx.conn())
                                .await
                                .map_err(CoreError::from_sqlx)?;
                            Ok(WriteAction::Commit(()))
                        })
                    },
                )
                .await
                .expect("lock holder commit");
        });
        (locked_rx, proceed_tx, handle)
    }

    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<NotifyingOperationLogger> = Arc::new(NotifyingOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        logger.clone(),
        journal,
    ));

    let (alice, bottles): (UserId, Vec<HoneyBottleId>) =
        create_user_and_bottles(&tx_manager, 1, "alice", 1).await;
    let bottle_id: HoneyBottleId = bottles[0];

    // ケース 1: 先行ロックが t2 へ updated_at を進めている間に待機開始した Archive が成功すること。
    clock.advance_seconds(10); // t1
    let (locked_rx1, proceed_tx1, holder_1) = spawn_lock_holder(
        Arc::clone(&tx_manager),
        Arc::clone(&clock),
        bottle_id,
        "TestHoldLock1",
    );
    locked_rx1.await.expect("holder 1 acquired BEGIN IMMEDIATE");

    let started_rx1: oneshot::Receiver<JstDateTime> = logger.arm("ArchiveBottle");
    let tm_archive: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let archive_task = tokio::spawn(async move {
        execute_archive_bottle(
            tm_archive,
            alice,
            LogContext::empty(),
            ArchiveBottleCommand::new(bottle_id),
        )
        .await
    });
    let archive_started_at: JstDateTime = timeout(Duration::from_secs(5), started_rx1)
        .await
        .expect("archive operation did not start in time")
        .expect("archive started signal");
    wait_for_active_connections(&db.pool, 2).await;

    clock.advance_seconds(60); // t2 > t1
    let t2: JstDateTime = clock.now();
    assert!(archive_started_at < t2);
    let _ = proceed_tx1.send(());
    holder_1.await.expect("join holder 1");

    let archived: BottleStateTransitionOutput = archive_task
        .await
        .expect("join archive")
        .expect("archive must not fail with TIMESTAMP_REGRESSION");
    assert!(archived.changed);
    assert_eq!(archived.bottle.status(), BottleStatus::Archived);
    assert!(archived.bottle.updated_at() >= t2);

    // ケース 2: 同様にロック待機中に時刻が進んだ Restore が成功すること。
    let (locked_rx2, proceed_tx2, holder_2) = spawn_lock_holder(
        Arc::clone(&tx_manager),
        Arc::clone(&clock),
        bottle_id,
        "TestHoldLock2",
    );
    locked_rx2.await.expect("holder 2 acquired BEGIN IMMEDIATE");

    let started_rx2: oneshot::Receiver<JstDateTime> = logger.arm("RestoreBottle");
    let tm_restore: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let restore_task = tokio::spawn(async move {
        execute_restore_bottle(
            tm_restore,
            alice,
            LogContext::empty(),
            RestoreBottleCommand::new(bottle_id),
        )
        .await
    });
    let restore_started_at: JstDateTime = timeout(Duration::from_secs(5), started_rx2)
        .await
        .expect("restore operation did not start in time")
        .expect("restore started signal");
    wait_for_active_connections(&db.pool, 2).await;

    clock.advance_seconds(60); // t3 > t2
    let t3: JstDateTime = clock.now();
    assert!(restore_started_at < t3);
    let _ = proceed_tx2.send(());
    holder_2.await.expect("join holder 2");

    let restored: BottleStateTransitionOutput = restore_task
        .await
        .expect("join restore")
        .expect("restore must not fail with TIMESTAMP_REGRESSION");
    assert!(restored.changed);
    assert_eq!(restored.bottle.status(), BottleStatus::Active);
    assert!(restored.bottle.updated_at() >= t3);

    // ケース 3: 同様にロック待機中に時刻が進んだ UpdateBottleManagementNumber が成功すること。
    let (locked_rx3, proceed_tx3, holder_3) = spawn_lock_holder(
        Arc::clone(&tx_manager),
        Arc::clone(&clock),
        bottle_id,
        "TestHoldLock3",
    );
    locked_rx3.await.expect("holder 3 acquired BEGIN IMMEDIATE");

    let started_rx3: oneshot::Receiver<JstDateTime> = logger.arm("UpdateBottleManagementNumber");
    let tm_mgmt: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let mgmt_task = tokio::spawn(async move {
        execute_update_bottle_management_number(
            tm_mgmt,
            alice,
            LogContext::empty(),
            UpdateBottleManagementNumberCommand::new(
                bottle_id,
                Some(UserManagementNumber::from_input("RACE-01").expect("mgmt")),
            ),
        )
        .await
    });
    let mgmt_started_at: JstDateTime = timeout(Duration::from_secs(5), started_rx3)
        .await
        .expect("management number operation did not start in time")
        .expect("mgmt started signal");
    wait_for_active_connections(&db.pool, 2).await;

    clock.advance_seconds(60); // t4 > t3
    let t4: JstDateTime = clock.now();
    assert!(mgmt_started_at < t4);
    let _ = proceed_tx3.send(());
    holder_3.await.expect("join holder 3");

    let updated: BottleStateTransitionOutput = mgmt_task
        .await
        .expect("join mgmt")
        .expect("management number update must not fail with TIMESTAMP_REGRESSION");
    assert!(updated.changed);
    assert_eq!(
        updated.bottle.user_management_number().expect("set").as_str(),
        "RACE-01"
    );
    assert!(updated.bottle.updated_at() >= t4);
}
