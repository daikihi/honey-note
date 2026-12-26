//! 同時実行・RequestID 冪等性・連番採番テスト（T-13）。

mod common;

use common::fake_clock::default_test_clock;
use common::fault_journal::FaultJournalSink;
use common::TestDb;
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::Arc;
use v2_core::clock::FixedJstClock;
use v2_core::domain::command::{
    CreateHoneyBottlesCommand, CreateProductCommand, CreateVariantCommand,
};
use v2_core::domain::entity::PurchaseInfo;
use v2_core::domain::id::{RequestId, UserId, VariantId};
use v2_core::domain::values::{HoneyProductName, PurchaseDate, PurchasePlace};
use v2_core::error::{CoreError, ErrorCode};
use v2_core::logging::{InMemoryOperationLogger, LogContext};
use v2_core::persistence::{TransactionManager, WriteAction, WriteTransaction};
use v2_core::use_case::{
    execute_create_honey_bottles, execute_create_product, execute_create_variant,
    CreateHoneyBottlesOutput, CreateProductOutput, CreateVariantOutput,
};

async fn setup_user_and_variant(
    tx_manager: &Arc<TransactionManager>,
    user_id: i64,
    username: &str,
) -> (UserId, VariantId) {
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
            HoneyProductName::from_input("アカシア蜂蜜").expect("name"),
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

    (actor, variant.variant.id())
}

/// 同一 RequestId＋同一正規化 Command の再送で CommitSeq・Journal 不変リプレイされ、異 Command は ConflictError となること
#[tokio::test]
async fn replays_same_normalized_command_without_advancing_commit_seq_and_conflicts_on_different_command(
) {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal.clone(),
    ));

    let (actor, variant_id): (UserId, VariantId) =
        setup_user_and_variant(&tx_manager, 1, "alice").await;
    let req_id: RequestId = RequestId::new_v4();

    let first_cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_id,
        variant_id,
        NonZeroU32::new(2).expect("qty 2"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-21").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("  道の駅  ").expect("place")),
        },
    );
    let first: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        first_cmd,
    )
    .await
    .expect("first create");
    assert!(!first.replayed);
    assert_eq!(first.bottles.len(), 2);

    let synced_after_first: usize = journal.synced_record_count();
    let max_seq_after_first: i64 = sqlx::query_scalar("SELECT MAX(commit_seq) FROM db_transactions")
        .fetch_one(&db.pool)
        .await
        .expect("max commit_seq");

    // 同一正規化値（空白除去後一致）でリプレイ
    let replay_cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_id,
        variant_id,
        NonZeroU32::new(2).expect("qty 2"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-21").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("道の駅").expect("place")),
        },
    );
    let replayed: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        replay_cmd,
    )
    .await
    .expect("replayed create");
    assert!(replayed.replayed);
    assert_eq!(replayed.commit_seq, first.commit_seq);
    assert_eq!(replayed.bottles, first.bottles);
    assert_eq!(journal.synced_record_count(), synced_after_first);

    let max_seq_after_replay: i64 =
        sqlx::query_scalar("SELECT MAX(commit_seq) FROM db_transactions")
            .fetch_one(&db.pool)
            .await
            .expect("max commit_seq");
    assert_eq!(max_seq_after_replay, max_seq_after_first);

    // 同一 RequestId で quantity が異なる Command は ConflictError(IDEMPOTENCY_CONFLICT)
    let conflicting_cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_id,
        variant_id,
        NonZeroU32::new(3).expect("qty 3"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-21").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("道の駅").expect("place")),
        },
    );
    let err: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        conflicting_cmd,
    )
    .await
    .expect_err("must reject conflicting command");
    assert_eq!(err.error_code(), ErrorCode::ConflictError);
    match err {
        CoreError::Conflict(c) => assert_eq!(c.code, "IDEMPOTENCY_CONFLICT"),
        other => panic!("expected ConflictError, got {other:?}"),
    }
}

/// 同一 RequestId での並行リクエストが 1 回のみ作成され残りが同一 CommitSeq でリプレイされること
#[tokio::test]
async fn concurrent_identical_request_id_creates_once_and_replays_others() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal,
    ));

    let (actor, variant_id): (UserId, VariantId) =
        setup_user_and_variant(&tx_manager, 1, "alice").await;
    let shared_req_id: RequestId = RequestId::new_v4();

    let mut handles = Vec::new();
    for _ in 0..6 {
        let tm: Arc<TransactionManager> = Arc::clone(&tx_manager);
        let cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
            shared_req_id,
            variant_id,
            NonZeroU32::new(2).expect("qty 2"),
            PurchaseInfo::default(),
        );
        handles.push(tokio::spawn(async move {
            execute_create_honey_bottles(tm, actor, LogContext::empty(), cmd).await
        }));
    }

    let mut outputs: Vec<CreateHoneyBottlesOutput> = Vec::new();
    for handle in handles {
        let out: CreateHoneyBottlesOutput = handle
            .await
            .expect("join task")
            .expect("create or replay must succeed");
        outputs.push(out);
    }

    let created_count: usize = outputs.iter().filter(|o| !o.replayed).count();
    let replayed_count: usize = outputs.iter().filter(|o| o.replayed).count();
    assert_eq!(created_count, 1);
    assert_eq!(replayed_count, 5);

    let expected_commit_seq = outputs[0].commit_seq;
    let expected_bottles = &outputs[0].bottles;
    for out in &outputs {
        assert_eq!(out.commit_seq, expected_commit_seq);
        assert_eq!(&out.bottles, expected_bottles);
    }

    let total_bottles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_bottles")
        .fetch_one(&db.pool)
        .await
        .expect("count bottles");
    assert_eq!(total_bottles, 2);
}

/// 異なる RequestId での並行リクエストが連番衝突・欠番なく連続採番されること
#[tokio::test]
async fn concurrent_distinct_requests_allocate_unique_contiguous_serial_numbers() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal,
    ));

    let (actor, variant_id): (UserId, VariantId) =
        setup_user_and_variant(&tx_manager, 1, "alice").await;

    let mut handles = Vec::new();
    for _ in 0..5 {
        let tm: Arc<TransactionManager> = Arc::clone(&tx_manager);
        let cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            variant_id,
            NonZeroU32::new(3).expect("qty 3"),
            PurchaseInfo::default(),
        );
        handles.push(tokio::spawn(async move {
            execute_create_honey_bottles(tm, actor, LogContext::empty(), cmd).await
        }));
    }

    let mut all_serials: HashSet<u64> = HashSet::new();
    for handle in handles {
        let out: CreateHoneyBottlesOutput = handle
            .await
            .expect("join task")
            .expect("concurrent create must succeed");
        assert!(!out.replayed);
        assert_eq!(out.bottles.len(), 3);
        for item in out.bottles {
            assert!(
                all_serials.insert(item.serial_number.as_u64()),
                "duplicate serial detected"
            );
        }
    }

    let expected: HashSet<u64> = (1..=15).collect();
    assert_eq!(all_serials, expected);
}

/// 別ユーザー間で偶然同じ RequestId を送信しても互いに干渉せず独立に作成されること
#[tokio::test]
async fn allows_identical_request_id_independently_across_different_users() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal,
    ));

    let (alice, alice_var): (UserId, VariantId) =
        setup_user_and_variant(&tx_manager, 1, "alice").await;
    let (bob, bob_var): (UserId, VariantId) = setup_user_and_variant(&tx_manager, 2, "bob").await;
    let shared_req_id: RequestId = RequestId::new_v4();

    let alice_out: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            shared_req_id,
            alice_var,
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("alice create");
    assert!(!alice_out.replayed);

    let bob_out: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        bob,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            shared_req_id,
            bob_var,
            NonZeroU32::new(2).expect("qty 2"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("bob create with same request_id");
    assert!(!bob_out.replayed);
    assert_ne!(bob_out.commit_seq, alice_out.commit_seq);
    assert_eq!(bob_out.bottles.len(), 2);
}

/// 親 Product 改変後でも同一 Command リプレイが成功し、また初回失敗後の同一 RequestId 再送が成功すること
#[tokio::test]
async fn replays_after_master_product_mutation_and_allows_retry_after_failed_attempt() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal,
    ));

    let (alice, alice_var): (UserId, VariantId) =
        setup_user_and_variant(&tx_manager, 1, "alice").await;

    // 1. まず不在 variant_id で失敗した RequestId は idempotency_keys に残らないため、修正再送で成功すること。
    let retry_req_id: RequestId = RequestId::new_v4();
    let first_fail: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            retry_req_id,
            VariantId::new(9999).expect("missing var"),
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("missing variant must fail");
    assert_eq!(first_fail.error_code(), ErrorCode::NotFoundError);

    let recovered: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            retry_req_id,
            alice_var,
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("retry after failed attempt must succeed");
    assert!(!recovered.replayed);

    // 2. 親 Product 名を改変した後に同じ RequestId＋Command を再送しても、
    //    Fingerprint に Product 内容は含めない仕様（§13.3）のため正常リプレイとなること。
    tx_manager
        .execute_write(
            "TestMutateMasterName",
            LogContext::empty(),
            |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query("UPDATE honey_products SET name_jp = '改名後アカシア'")
                        .execute(wtx.conn())
                        .await
                        .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("mutate product name");

    let replayed: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            retry_req_id,
            alice_var,
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("replay after master change must succeed");
    assert!(replayed.replayed);
    assert_eq!(replayed.commit_seq, recovered.commit_seq);
    assert_eq!(replayed.bottles, recovered.bottles);
}

/// 同一 RequestId で variant_id・purchased_on・purchase_place・fingerprint_version・operation_name が異なればすべて IDEMPOTENCY_CONFLICT となること
#[tokio::test]
async fn conflicts_on_different_variant_purchase_fingerprint_version_or_operation_name() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal,
    ));

    let (alice, var1): (UserId, VariantId) = setup_user_and_variant(&tx_manager, 1, "alice").await;
    let prod2: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("別商品").expect("name"),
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
    .expect("prod2");
    let var2: VariantId = execute_create_variant(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(prod2.product.id(), None, None, None, None),
    )
    .await
    .expect("var2")
    .variant
    .id();

    let req_id: RequestId = RequestId::new_v4();
    execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            req_id,
            var1,
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo {
                purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
                purchase_place: Some(PurchasePlace::from_input("店舗A").expect("place")),
            },
        ),
    )
    .await
    .expect("initial create");

    // 1. variant_id 違い
    let diff_var = CreateHoneyBottlesCommand::new(
        req_id,
        var2,
        NonZeroU32::new(1).expect("qty 1"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("店舗A").expect("place")),
        },
    );
    // 2. purchased_on 違い
    let diff_date = CreateHoneyBottlesCommand::new(
        req_id,
        var1,
        NonZeroU32::new(1).expect("qty 1"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-21").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("店舗A").expect("place")),
        },
    );
    // 3. purchase_place 違い
    let diff_place = CreateHoneyBottlesCommand::new(
        req_id,
        var1,
        NonZeroU32::new(1).expect("qty 1"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("店舗B").expect("place")),
        },
    );

    for cmd in [diff_var, diff_date, diff_place] {
        let err: CoreError =
            execute_create_honey_bottles(Arc::clone(&tx_manager), alice, LogContext::empty(), cmd)
                .await
                .expect_err("must conflict");
        assert_eq!(err.error_code(), ErrorCode::ConflictError);
    }

    // 4. fingerprint_version = 2 が保存されているレコードとの不一致も ConflictError
    let req_v2: RequestId = RequestId::new_v4();
    let cmd_v2: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_v2,
        var1,
        NonZeroU32::new(1).expect("qty 1"),
        PurchaseInfo::default(),
    );
    let fp_v2: String = cmd_v2
        .canonical_fingerprint_v1()
        .expect("fp")
        .as_str()
        .to_string();
    let req_v2_str: String = req_v2.to_hyphenated_lower();
    tx_manager
        .execute_write(
            "TestSeedFutureVersionIdem",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let seq = wtx.ensure_commit_seq().await?;
                    sqlx::query(
                        "INSERT INTO idempotency_keys \
                         (owner_user_id, request_id, operation_name, fingerprint_version, \
                          command_fingerprint, response_json, commit_seq, created_at) \
                         VALUES (1, ?, 'CreateHoneyBottles', 2, ?, '{\"bottles\":[]}', ?, '2026-12-22T00:00:00.000+09:00')",
                    )
                    .bind(&req_v2_str)
                    .bind(&fp_v2)
                    .bind(seq.to_db_i64()?)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed v2 idem");

    let err_v2: CoreError =
        execute_create_honey_bottles(Arc::clone(&tx_manager), alice, LogContext::empty(), cmd_v2)
            .await
            .expect_err("version mismatch must conflict");
    assert_eq!(err_v2.error_code(), ErrorCode::ConflictError);

    // 5. operation_name が別操作のレコードとの衝突も ConflictError
    let req_other_op: RequestId = RequestId::new_v4();
    let cmd_other_op: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_other_op,
        var1,
        NonZeroU32::new(1).expect("qty 1"),
        PurchaseInfo::default(),
    );
    let fp_other: String = cmd_other_op
        .canonical_fingerprint_v1()
        .expect("fp")
        .as_str()
        .to_string();
    let req_other_str: String = req_other_op.to_hyphenated_lower();
    tx_manager
        .execute_write(
            "TestSeedOtherOpIdem",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let seq = wtx.ensure_commit_seq().await?;
                    sqlx::query(
                        "INSERT INTO idempotency_keys \
                         (owner_user_id, request_id, operation_name, fingerprint_version, \
                          command_fingerprint, response_json, commit_seq, created_at) \
                         VALUES (1, ?, 'OtherOperation', 1, ?, '{\"bottles\":[]}', ?, '2026-12-22T00:00:00.000+09:00')",
                    )
                    .bind(&req_other_str)
                    .bind(&fp_other)
                    .bind(seq.to_db_i64()?)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed other op idem");

    let err_other_op: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        cmd_other_op,
    )
    .await
    .expect_err("operation mismatch must conflict");
    assert_eq!(err_other_op.error_code(), ErrorCode::ConflictError);
}

/// 同一 RequestId へ異なる内容のコマンドを並列実行したとき、1 件のみ作成成功し他方が ConflictError となること
#[tokio::test]
async fn concurrent_same_request_id_with_conflicting_payloads_commits_one_and_conflicts_other() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger,
        journal,
    ));

    let (alice, var1): (UserId, VariantId) = setup_user_and_variant(&tx_manager, 1, "alice").await;
    let shared_req_id: RequestId = RequestId::new_v4();

    let tm1: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let tm2: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let h1 = tokio::spawn(async move {
        execute_create_honey_bottles(
            tm1,
            alice,
            LogContext::empty(),
            CreateHoneyBottlesCommand::new(
                shared_req_id,
                var1,
                NonZeroU32::new(1).expect("qty 1"),
                PurchaseInfo::default(),
            ),
        )
        .await
    });
    let h2 = tokio::spawn(async move {
        execute_create_honey_bottles(
            tm2,
            alice,
            LogContext::empty(),
            CreateHoneyBottlesCommand::new(
                shared_req_id,
                var1,
                NonZeroU32::new(2).expect("qty 2"),
                PurchaseInfo::default(),
            ),
        )
        .await
    });

    let r1 = h1.await.expect("join h1");
    let r2 = h2.await.expect("join h2");

    match (r1, r2) {
        (Ok(ok), Err(err)) | (Err(err), Ok(ok)) => {
            assert!(!ok.replayed);
            assert_eq!(err.error_code(), ErrorCode::ConflictError);
            let total_bottles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_bottles")
                .fetch_one(&db.pool)
                .await
                .expect("count bottles");
            assert_eq!(total_bottles as usize, ok.bottles.len());
        }
        (a, b) => panic!("expected exactly 1 Ok and 1 ConflictError, got ({a:?}, {b:?})"),
    }
}
