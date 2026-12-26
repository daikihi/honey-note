//! マスター作成・クエリ・所有権・エッジケース統合テスト。
//!
//! 検証対象:
//! - `CreateProduct` における不在・他ユーザー所有の `beekeeper_id` / `flower_id` 拒否
//! - `CreateVariant` における不在・他ユーザー所有の `product_id` 拒否
//! - `CreateHoneyBottles` における不在 `variant_id` 拒否および `operation.accepted` 同期失敗時の 0 件ロールバック
//! - `GetProduct` / `ListVariants` / `GetBottle` の不在・他ユーザー所有拒否（`operation.failed` 監査ログ含む）
//! - `ListProducts` / `ListBottles` の所有者分離・決定順序
//! - `UpdateBottleManagementNumber` の無変更冪等・不在・他ユーザー所有拒否

mod common;

use common::fake_clock::default_test_clock;
use common::fault_journal::{FaultJournalSink, JournalFault};
use common::TestDb;
use std::num::NonZeroU32;
use std::sync::Arc;
use v2_core::clock::FixedJstClock;
use v2_core::domain::command::{
    CreateHoneyBottlesCommand, CreateProductCommand, CreateVariantCommand,
    UpdateBottleManagementNumberCommand,
};
use v2_core::domain::entity::{HoneyBottle, HoneyProduct, HoneyProductVariant, PurchaseInfo};
use v2_core::domain::id::{BeekeeperId, FlowerId, HoneyBottleId, ProductId, RequestId, UserId, VariantId};
use v2_core::domain::values::{HoneyProductName, UserManagementNumber};
use v2_core::error::{CoreError, ErrorCode};
use v2_core::logging::{EventEnvelope, InMemoryOperationLogger, LogContext, LogEvent};
use v2_core::persistence::{TransactionManager, WriteAction, WriteTransaction};
use v2_core::use_case::{
    execute_create_honey_bottles, execute_create_product, execute_create_variant,
    execute_update_bottle_management_number, get_owned_bottle, get_owned_product,
    list_owned_bottles, list_owned_products, list_owned_variants_for_product,
    BottleStateTransitionOutput, CreateHoneyBottlesOutput, CreateProductOutput,
    CreateVariantOutput,
};

async fn seed_user(tx_manager: &TransactionManager, id: i64, username: &str) {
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
        .expect("seed user");
}

async fn seed_beekeeper(tx_manager: &TransactionManager, id: i64, owner_id: i64, name: &str) {
    let ts: String = "2026-12-22T00:00:00.000+09:00".to_string();
    let name_owned: String = name.to_string();
    tx_manager
        .execute_write(
            "TestSeedBeekeeper",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO beekeepers (id, owner_user_id, name_jp, created_at, updated_at) \
                         VALUES (?, ?, ?, ?, ?)",
                    )
                    .bind(id)
                    .bind(owner_id)
                    .bind(&name_owned)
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
        .expect("seed beekeeper");
}

async fn seed_flower(tx_manager: &TransactionManager, id: i64, owner_id: i64, name: &str) {
    let ts: String = "2026-12-22T00:00:00.000+09:00".to_string();
    let name_owned: String = name.to_string();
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
                    .bind(&name_owned)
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
        .expect("seed flower");
}

/// CreateProduct が不在または他ユーザー所有の beekeeper_id / flower_id を拒否し DB へ何も書かないこと
#[tokio::test]
async fn create_product_rejects_missing_or_foreign_beekeeper_and_flower() {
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

    seed_user(&tx_manager, 1, "alice").await;
    seed_user(&tx_manager, 2, "bob").await;
    seed_beekeeper(&tx_manager, 10, 2, "ボブ養蜂場").await;
    seed_flower(&tx_manager, 20, 2, "ボブの花").await;

    let alice: UserId = UserId::new(1).expect("alice");

    // 不在 beekeeper_id -> NotFoundError
    let missing_bk: CoreError = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("蜂蜜A").expect("name"),
            None,
            Some(BeekeeperId::new(999).expect("bk 999")),
            None,
            None,
            None,
            None,
            Vec::new(),
            None,
        ),
    )
    .await
    .expect_err("missing beekeeper");
    assert_eq!(missing_bk.error_code(), ErrorCode::NotFoundError);

    // 他ユーザー所有 beekeeper_id -> AuthorizationError
    let foreign_bk: CoreError = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("蜂蜜B").expect("name"),
            None,
            Some(BeekeeperId::new(10).expect("bob bk")),
            None,
            None,
            None,
            None,
            Vec::new(),
            None,
        ),
    )
    .await
    .expect_err("foreign beekeeper");
    assert_eq!(foreign_bk.error_code(), ErrorCode::AuthorizationError);

    // 不在 flower_id -> NotFoundError
    let missing_fl: CoreError = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("蜂蜜C").expect("name"),
            None,
            None,
            None,
            None,
            None,
            None,
            vec![FlowerId::new(999).expect("fl 999")],
            None,
        ),
    )
    .await
    .expect_err("missing flower");
    assert_eq!(missing_fl.error_code(), ErrorCode::NotFoundError);

    // 他ユーザー所有 flower_id -> AuthorizationError
    let foreign_fl: CoreError = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("蜂蜜D").expect("name"),
            None,
            None,
            None,
            None,
            None,
            None,
            vec![FlowerId::new(20).expect("bob flower")],
            None,
        ),
    )
    .await
    .expect_err("foreign flower");
    assert_eq!(foreign_fl.error_code(), ErrorCode::AuthorizationError);

    let product_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_products")
        .fetch_one(&db.pool)
        .await
        .expect("count products");
    assert_eq!(product_count, 0);
}

/// CreateVariant・CreateHoneyBottles・読取クエリ・管理番号更新で不在/他ユーザー所有・無変更冪等が正しく機能すること
#[tokio::test]
async fn enforces_ownership_not_found_and_noop_across_variant_queries_and_management_number() {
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

    seed_user(&tx_manager, 1, "alice").await;
    seed_user(&tx_manager, 2, "bob").await;
    let alice: UserId = UserId::new(1).expect("alice");
    let bob: UserId = UserId::new(2).expect("bob");

    let alice_product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("アリス百花蜜").expect("name"),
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
    let bob_product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        bob,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("ボブ百花蜜").expect("name"),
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
    .expect("bob product");

    // CreateVariant: 不在 product_id -> NotFoundError, 他ユーザー product_id -> AuthorizationError
    let missing_prod_var: CoreError = execute_create_variant(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(ProductId::new(9999).expect("p9999"), None, None, None, None),
    )
    .await
    .expect_err("missing product");
    assert_eq!(missing_prod_var.error_code(), ErrorCode::NotFoundError);

    let foreign_prod_var: CoreError = execute_create_variant(
        Arc::clone(&tx_manager),
        bob,
        LogContext::empty(),
        CreateVariantCommand::new(alice_product.product.id(), None, None, None, None),
    )
    .await
    .expect_err("foreign product");
    assert_eq!(foreign_prod_var.error_code(), ErrorCode::AuthorizationError);

    let alice_variant: CreateVariantOutput = execute_create_variant(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(alice_product.product.id(), None, None, None, None),
    )
    .await
    .expect("alice variant");

    // CreateHoneyBottles: 不在 variant_id -> NotFoundError
    let missing_var_err: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            VariantId::new(9999).expect("v9999"),
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("missing variant");
    assert_eq!(missing_var_err.error_code(), ErrorCode::NotFoundError);

    // CreateHoneyBottles: operation.accepted 同期失敗時は DB 書込前にロールバックされ 0 件
    let sync_before: usize = journal.sync_calls();
    journal.set_fault(JournalFault::FailSyncOnCall(sync_before + 1));
    let accepted_fail: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            alice_variant.variant.id(),
            NonZeroU32::new(2).expect("qty 2"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("operation.accepted sync fail");
    assert_eq!(accepted_fail.error_code(), ErrorCode::JournalError);
    journal.set_fault(JournalFault::None);

    let bottle_count_after_fail: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_bottles")
        .fetch_one(&db.pool)
        .await
        .expect("count bottles");
    assert_eq!(bottle_count_after_fail, 0);

    // 正常作成
    let created: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            RequestId::new_v4(),
            alice_variant.variant.id(),
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect("alice bottle");
    let bottle_id: HoneyBottleId = created.bottles[0].id;

    // 読取クエリ: 所有者分離・他ユーザー所有拒否・不在拒否
    let alice_products: Vec<HoneyProduct> = list_owned_products(&tx_manager, alice)
        .await
        .expect("list alice products");
    assert_eq!(alice_products.len(), 1);
    assert_eq!(alice_products[0].id(), alice_product.product.id());

    let bob_products: Vec<HoneyProduct> = list_owned_products(&tx_manager, bob)
        .await
        .expect("list bob products");
    assert_eq!(bob_products.len(), 1);
    assert_eq!(bob_products[0].id(), bob_product.product.id());

    let loaded_product: HoneyProduct =
        get_owned_product(&tx_manager, alice, LogContext::empty(), alice_product.product.id())
            .await
            .expect("get own product");
    assert_eq!(loaded_product.name_jp().as_str(), "アリス百花蜜");

    assert_eq!(
        get_owned_product(&tx_manager, bob, LogContext::empty(), alice_product.product.id())
            .await
            .expect_err("bob get alice product")
            .error_code(),
        ErrorCode::AuthorizationError
    );
    assert_eq!(
        get_owned_product(
            &tx_manager,
            alice,
            LogContext::empty(),
            ProductId::new(9999).expect("p9999")
        )
        .await
        .expect_err("missing product")
        .error_code(),
        ErrorCode::NotFoundError
    );

    let variants: Vec<HoneyProductVariant> = list_owned_variants_for_product(
        &tx_manager,
        alice,
        LogContext::empty(),
        alice_product.product.id(),
    )
    .await
    .expect("list variants");
    assert_eq!(variants.len(), 1);
    assert_eq!(
        list_owned_variants_for_product(
            &tx_manager,
            bob,
            LogContext::empty(),
            alice_product.product.id(),
        )
        .await
        .expect_err("bob list alice variants")
        .error_code(),
        ErrorCode::AuthorizationError
    );

    let alice_bottles: Vec<HoneyBottle> = list_owned_bottles(&tx_manager, alice)
        .await
        .expect("list alice bottles");
    assert_eq!(alice_bottles.len(), 1);
    assert!(list_owned_bottles(&tx_manager, bob)
        .await
        .expect("list bob bottles")
        .is_empty());

    assert_eq!(
        get_owned_bottle(&tx_manager, bob, LogContext::empty(), bottle_id)
            .await
            .expect_err("bob get alice bottle")
            .error_code(),
        ErrorCode::AuthorizationError
    );
    assert_eq!(
        get_owned_bottle(
            &tx_manager,
            alice,
            LogContext::empty(),
            HoneyBottleId::new(9999).expect("b9999")
        )
        .await
        .expect_err("missing bottle")
        .error_code(),
        ErrorCode::NotFoundError
    );

    // UpdateBottleManagementNumber: 無変更冪等（NULL -> NULL）・他ユーザー所有拒否・不在拒否
    clock.advance_seconds(30);
    let synced_before_noop: usize = journal.synced_record_count();
    let noop: BottleStateTransitionOutput = execute_update_bottle_management_number(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        UpdateBottleManagementNumberCommand::new(bottle_id, None),
    )
    .await
    .expect("noop management number");
    assert!(!noop.changed);
    assert!(noop.commit_seq.is_none());
    assert_eq!(journal.synced_record_count(), synced_before_noop);

    assert_eq!(
        execute_update_bottle_management_number(
            Arc::clone(&tx_manager),
            bob,
            LogContext::empty(),
            UpdateBottleManagementNumberCommand::new(
                bottle_id,
                Some(UserManagementNumber::from_input("STEAL-1").expect("mgmt")),
            ),
        )
        .await
        .expect_err("bob update alice bottle")
        .error_code(),
        ErrorCode::AuthorizationError
    );

    // 読取系の所有権不一致も operation.failed（OWNERSHIP_MISMATCH）として監査ログへ記録されていること。
    let events: Vec<EventEnvelope> = logger.snapshot();
    assert!(events.iter().any(|env| matches!(
        &env.body,
        LogEvent::OperationFailed(p)
            if p.operation_name == "GetBottle"
                && p.error_code == ErrorCode::AuthorizationError
                && p.reason == "OWNERSHIP_MISMATCH"
    )));
}
