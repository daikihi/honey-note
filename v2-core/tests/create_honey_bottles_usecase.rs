//! `CreateHoneyBottles` ユースケース統合テスト（T-12：原子作成・独立 Snapshot・途中失敗 0 件・連番・所有権・3B 突合）。

mod common;

use common::fake_clock::default_test_clock;
use common::fault_journal::{FaultJournalSink, JournalFault};
use common::TestDb;
use std::num::NonZeroU32;
use std::sync::Arc;
use v2_core::clock::{Clock, FixedJstClock};
use v2_core::domain::command::{
    CreateHoneyBottlesCommand, CreateProductCommand, CreateVariantCommand,
};
use v2_core::domain::entity::{HoneyBottle, PurchaseInfo};
use v2_core::domain::id::{BeekeeperId, FlowerId, RequestId, UserId};
use v2_core::domain::values::{
    HarvestYear, HoneyProductName, PositiveGrams, PurchaseDate, PurchasePlace, SingleLineText,
    VariantLabel,
};
use v2_core::error::{CoreError, ErrorCode};
use v2_core::logging::{EventEnvelope, InMemoryOperationLogger, LogContext, LogEvent};
use v2_core::persistence::{
    HoneyBottleRepository, TransactionManager, WriteAction, WriteTransaction,
};
use v2_core::use_case::{
    execute_create_honey_bottles, execute_create_product, execute_create_variant,
    CreateHoneyBottlesOutput, CreateProductOutput, CreateVariantOutput,
};

async fn insert_user(tx_manager: &TransactionManager, id: i64, username: &str) {
    let ts: String = "2026-12-22T00:00:00.000+09:00".to_string();
    let uname: String = username.to_string();
    let email_hash: String = format!("hash-{username}");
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
                    .bind(id)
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
}

async fn insert_beekeeper(
    tx_manager: &TransactionManager,
    id: i64,
    owner_id: i64,
    name_jp: &str,
) {
    let ts: String = "2026-12-22T00:00:00.000+09:00".to_string();
    let name: String = name_jp.to_string();
    tx_manager
        .execute_write(
            "TestSeedBeekeeper",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO beekeepers (id, owner_user_id, name_jp, name_en, created_at, updated_at) \
                         VALUES (?, ?, ?, ?, ?, ?)",
                    )
                    .bind(id)
                    .bind(owner_id)
                    .bind(&name)
                    .bind("Matsumoto Apiary")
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
        .expect("insert beekeeper");
}

async fn insert_flower(tx_manager: &TransactionManager, id: i64, owner_id: i64, name_jp: &str) {
    let ts: String = "2026-12-22T00:00:00.000+09:00".to_string();
    let name: String = name_jp.to_string();
    tx_manager
        .execute_write(
            "TestSeedFlower",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO flowers (id, owner_user_id, name_jp, created_at, updated_at) \
                         VALUES (?, ?, ?, ?, ?)",
                    )
                    .bind(id)
                    .bind(owner_id)
                    .bind(&name)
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
        .expect("insert flower");
}

/// quantity=3 の原子作成で独立 Snapshot 3 件・連番・3B 監査イベント一致・マスター改変非波及を検証すること
#[tokio::test]
async fn creates_n_bottles_atomically_with_independent_snapshots_and_3b_journal_match() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock.clone(),
        logger.clone(),
        journal.clone(),
    ));
    insert_user(&tx_manager, 42, "alice").await;
    insert_beekeeper(&tx_manager, 10, 42, "松本養蜂場").await;
    insert_flower(&tx_manager, 100, 42, "アカシア").await;
    insert_flower(&tx_manager, 101, 42, "レンゲ").await;
    let actor: UserId = UserId::new(42).expect("user 42");

    let product_out: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("信州アカシア").expect("name"),
            Some(HoneyProductName::from_input("Shinshu Acacia").expect("en")),
            Some(BeekeeperId::new(10).expect("bk")),
            Some(SingleLineText::from_input("honey_type", "単花蜜").expect("type")),
            Some(SingleLineText::from_input("origin_country", "日本").expect("country")),
            Some(SingleLineText::from_input("origin_region", "長野県").expect("region")),
            Some(SingleLineText::from_input("origin_city", "松本市").expect("city")),
            vec![
                FlowerId::new(101).expect("f101"),
                FlowerId::new(100).expect("f100"),
                FlowerId::new(100).expect("dup"),
            ],
            None,
        ),
    )
    .await
    .expect("create product");

    let variant_out: CreateVariantOutput = execute_create_variant(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateVariantCommand::new(
            product_out.product.id(),
            Some(VariantLabel::from_input("300g 瓶").expect("label")),
            Some(HarvestYear::new(2026).expect("year")),
            Some(PositiveGrams::new(300).expect("grams")),
            None,
        ),
    )
    .await
    .expect("create variant");

    let req_id: RequestId = RequestId::new_v4();
    let create_cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_id,
        variant_out.variant.id(),
        NonZeroU32::new(3).expect("qty 3"),
        PurchaseInfo {
            purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
            purchase_place: Some(PurchasePlace::from_input("松本道の駅").expect("place")),
        },
    );

    let out: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        create_cmd,
    )
    .await
    .expect("create 3 bottles");

    assert!(!out.replayed);
    assert_eq!(out.request_id, req_id);
    assert_eq!(out.bottles.len(), 3);
    assert_eq!(out.bottles[0].display_management_number, "U42-000001");
    assert_eq!(out.bottles[1].display_management_number, "U42-000002");
    assert_eq!(out.bottles[2].display_management_number, "U42-000003");

    // 親 Product の名前と花構成を後から書き換えても、既存 3 本の独立 Snapshot と花構成は一切変わらない。
    let mutated_product_id: i64 = product_out.product.id().as_i64();
    tx_manager
        .execute_write(
            "TestMutateProductMaster",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query("UPDATE honey_products SET name_jp = '改名済み商品' WHERE id = ?")
                        .bind(mutated_product_id)
                        .execute(wtx.conn())
                        .await
                        .map_err(CoreError::from_sqlx)?;
                    sqlx::query("DELETE FROM honey_product_flowers WHERE product_id = ?")
                        .bind(mutated_product_id)
                        .execute(wtx.conn())
                        .await
                        .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("mutate product master");

    let bottle_repo: HoneyBottleRepository = HoneyBottleRepository::new(db.pool.clone());
    for item in &out.bottles {
        let loaded: HoneyBottle = bottle_repo
            .find_by_id_without_transaction(item.id)
            .await
            .expect("load bottle")
            .expect("bottle exists");
        assert_eq!(loaded.product_snapshot().name_jp().as_str(), "信州アカシア");
        assert_eq!(
            loaded
                .product_snapshot()
                .beekeeper_name_jp()
                .expect("bk jp")
                .as_str(),
            "松本養蜂場"
        );
        assert_eq!(
            loaded.product_snapshot().flower_ids(),
            &[
                FlowerId::new(100).expect("f100"),
                FlowerId::new(101).expect("f101"),
            ]
        );
        assert_eq!(
            loaded
                .product_snapshot()
                .origin_city()
                .expect("city")
                .as_str(),
            "松本市"
        );
    }

    // RecoveryJournal 上で CreateHoneyBottles の operation.accepted と transaction.prepared が
    // 同一 transaction_id・同一 commit_seq で記録されていること（方式 3B 突合）。
    let records: Vec<EventEnvelope> = journal
        .active_segment()
        .records
        .iter()
        .map(|bytes| serde_json::from_slice::<EventEnvelope>(bytes).expect("decode envelope"))
        .collect();
    let accepted: &EventEnvelope = records
        .iter()
        .find(|env| {
            matches!(
                &env.body,
                LogEvent::OperationAccepted(p) if p.operation_name == "CreateHoneyBottles"
            )
        })
        .expect("operation.accepted for CreateHoneyBottles");
    let prepared: &EventEnvelope = records
        .iter()
        .find(|env| {
            matches!(
                &env.body,
                LogEvent::TransactionPrepared(p) if p.provisional_commit_seq == out.commit_seq
            )
        })
        .expect("transaction.prepared for CreateHoneyBottles");
    assert_eq!(accepted.context.transaction_id, prepared.context.transaction_id);
    assert_eq!(accepted.context.commit_seq, Some(out.commit_seq));
    assert_eq!(prepared.context.commit_seq, Some(out.commit_seq));
}

/// 6 桁を超えるユーザー内連番（1_000_001）が切り詰められずに U42-1000001 と整形されること
#[tokio::test]
async fn formats_serial_number_exceeding_six_digits_without_truncation() {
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
    insert_user(&tx_manager, 42, "alice").await;
    let actor: UserId = UserId::new(42).expect("user 42");

    // 既存の高水位を 1_000_000 に設定しておく。
    let now_str: String = clock.now().to_rfc3339_millis();
    tx_manager
        .execute_write(
            "TestSeedSequence",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO user_bottle_sequences (user_id, last_serial, updated_at) VALUES (?, ?, ?)",
                    )
                    .bind(42_i64)
                    .bind(1_000_000_i64)
                    .bind(&now_str)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed sequence");

    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("百花蜜").expect("name"),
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
    .expect("create product");
    let variant: CreateVariantOutput = execute_create_variant(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("create variant");

    let out: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            variant.variant.id(),
            NonZeroU32::new(2).expect("qty 2"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("create 2 bottles");

    assert_eq!(out.bottles[0].display_management_number, "U42-1000001");
    assert_eq!(out.bottles[1].display_management_number, "U42-1000002");
}

/// 途中障害（transaction.prepared の Journal 同期失敗）で全件ロールバックされボトル 0 件・連番未進行であること
#[tokio::test]
async fn rolls_back_entire_batch_to_zero_bottles_on_mid_transaction_journal_failure() {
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
    insert_user(&tx_manager, 1, "alice").await;
    let actor: UserId = UserId::new(1).expect("user 1");

    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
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
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("variant");

    // 次の CreateHoneyBottles で operation.accepted (call N+1) は成功させ、
    // transaction.prepared (call N+2) の sync を失敗させる。
    let sync_before: usize = journal.sync_calls();
    journal.set_fault(JournalFault::FailSyncOnCall(sync_before + 2));

    let err: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            variant.variant.id(),
            NonZeroU32::new(5).expect("qty 5"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("must fail on prepared sync error");
    assert_eq!(err.error_code(), ErrorCode::JournalError);

    let bottle_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_bottles")
        .fetch_one(&db.pool)
        .await
        .expect("count bottles");
    let seq_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_bottle_sequences")
        .fetch_one(&db.pool)
        .await
        .expect("count sequences");
    let idem_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM idempotency_keys")
        .fetch_one(&db.pool)
        .await
        .expect("count idempotency");
    assert_eq!(bottle_count, 0);
    assert_eq!(seq_count, 0);
    assert_eq!(idem_count, 0);
}

/// 他ユーザー所有の Variant を指定した CreateHoneyBottles が AuthorizationError と operation.failed を返すこと
#[tokio::test]
async fn rejects_create_honey_bottles_for_other_users_variant() {
    let db: TestDb = TestDb::new().await;
    let clock: Arc<FixedJstClock> = default_test_clock();
    let logger: Arc<InMemoryOperationLogger> = Arc::new(InMemoryOperationLogger::new());
    let journal: Arc<FaultJournalSink> = Arc::new(FaultJournalSink::new());
    let tx_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
        db.pool.clone(),
        clock,
        logger.clone(),
        journal,
    ));
    insert_user(&tx_manager, 1, "alice").await;
    insert_user(&tx_manager, 2, "bob").await;

    let alice: UserId = UserId::new(1).expect("alice");
    let bob: UserId = UserId::new(2).expect("bob");

    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("アリスの蜂蜜").expect("name"),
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
    .expect("alice product");
    let variant: CreateVariantOutput = execute_create_variant(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("alice variant");

    let err: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        bob,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            variant.variant.id(),
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("bob must not create bottle from alice variant");
    assert_eq!(err.error_code(), ErrorCode::AuthorizationError);

    let events: Vec<EventEnvelope> = logger.snapshot();
    assert!(events.iter().any(|env| matches!(
        &env.body,
        LogEvent::OperationFailed(p)
            if p.operation_name == "CreateHoneyBottles"
                && p.error_code == ErrorCode::AuthorizationError
                && p.reason == "OWNERSHIP_MISMATCH"
    )));
}

/// 高水位が i64::MAX に達している状態で連番採番すると DaoConversionError で拒否され 0 件のまま維持されること
#[tokio::test]
async fn rejects_serial_number_overflow_beyond_i64_max_without_partial_inserts() {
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

    insert_user(&tx_manager, 1, "alice").await;
    let actor: UserId = UserId::new(1).expect("user 1");
    let now_str: String = clock.now().to_rfc3339_millis();
    tx_manager
        .execute_write(
            "TestSeedMaxSerial",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO user_bottle_sequences (user_id, last_serial, updated_at) VALUES (?, ?, ?)",
                    )
                    .bind(1_i64)
                    .bind(i64::MAX)
                    .bind(&now_str)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed i64::MAX sequence");

    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("上限テスト蜜").expect("name"),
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
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("variant");

    let err: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        actor,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            variant.variant.id(),
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("serial overflow beyond i64::MAX must fail");
    assert_eq!(err.error_code(), ErrorCode::DaoConversionError);

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_bottles")
        .fetch_one(&db.pool)
        .await
        .expect("count bottles");
    assert_eq!(count, 0);
}
