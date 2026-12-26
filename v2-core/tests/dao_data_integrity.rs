//! Phase 5 DAO / Repository の破損 DB レコード無修復拒否統合テスト（T-05 拡張）。
//!
//! 検証対象:
//! - 1:1 の `honey_bottle_product_snapshots` が欠損した `honey_bottles` 行で `DataIntegrityError` を返すこと
//! - `honey_products` / `honey_product_variants` / `honey_bottle_product_snapshots` の未正規化文字列・
//!   非 `+09:00` 日時・時刻逆転を自動修復せず `DataIntegrityError` で拒否すること
//! - `idempotency_keys` の破損 `response_json` や大文字 `command_fingerprint` を自動修復せず
//!   `DataIntegrityError` で拒否すること

mod common;

use common::fake_clock::default_test_clock;
use common::fault_journal::FaultJournalSink;
use common::TestDb;
use std::num::NonZeroU32;
use std::sync::Arc;
use v2_core::clock::FixedJstClock;
use v2_core::domain::command::{
    CreateHoneyBottlesCommand, CreateProductCommand, CreateVariantCommand,
};
use v2_core::domain::entity::PurchaseInfo;
use v2_core::domain::id::{HoneyBottleId, ProductId, RequestId, UserId, VariantId};
use v2_core::domain::values::HoneyProductName;
use v2_core::error::{CoreError, ErrorCode};
use v2_core::logging::{InMemoryOperationLogger, LogContext};
use v2_core::persistence::{
    HoneyBottleRepository, ProductRepository, TransactionManager, VariantRepository, WriteAction,
    WriteTransaction,
};
use v2_core::use_case::{
    execute_create_honey_bottles, execute_create_product, execute_create_variant,
    CreateProductOutput, CreateVariantOutput,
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

/// 1:1 の honey_bottle_product_snapshots が欠損したボトル読込で DataIntegrityError を返すこと
#[tokio::test]
async fn rejects_bottle_with_missing_product_snapshot_as_data_integrity_error() {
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

    seed_user(&tx_manager, 1, "alice").await;
    let alice: UserId = UserId::new(1).expect("alice");
    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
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
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("variant");

    let pid: i64 = product.product.id().as_i64();
    let vid: i64 = variant.variant.id().as_i64();
    let orphan_bottle_id: i64 = tx_manager
        .execute_write(
            "TestSeedOrphanBottle",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let ts: &str = "2026-12-22T00:00:00.000+09:00";
                    let id: i64 = sqlx::query_scalar(
                        "INSERT INTO honey_bottles \
                         (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
                         VALUES (1, ?, ?, 1, ?, ?) RETURNING id",
                    )
                    .bind(pid)
                    .bind(vid)
                    .bind(ts)
                    .bind(ts)
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(id))
                })
            },
        )
        .await
        .expect("seed orphan bottle")
        .value;

    let repo: HoneyBottleRepository = HoneyBottleRepository::new(db.pool.clone());
    let err: CoreError = repo
        .find_by_id_without_transaction(HoneyBottleId::new(orphan_bottle_id).expect("bid"))
        .await
        .expect_err("missing snapshot must return DataIntegrityError");
    assert_eq!(err.error_code(), ErrorCode::DataIntegrityError);
}

/// Product・Variant・Snapshot に直接保存された未正規化文字列・非 +09:00 日時・時刻逆転を自動修復せず DataIntegrityError で拒否すること
#[tokio::test]
async fn rejects_corrupted_product_variant_and_snapshot_rows_without_repair() {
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

    seed_user(&tx_manager, 1, "alice").await;

    // 1. 前後空白を含む未正規化 name_jp を持つ honey_products 行
    let bad_prod_id: i64 = tx_manager
        .execute_write(
            "TestSeedBadProduct",
            LogContext::empty(),
            |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let id: i64 = sqlx::query_scalar(
                        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
                         VALUES (1, '  未正規化  ', '2026-12-22T00:00:00.000+09:00', '2026-12-22T00:00:00.000+09:00') \
                         RETURNING id",
                    )
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(id))
                })
            },
        )
        .await
        .expect("seed bad product")
        .value;

    let product_repo: ProductRepository = ProductRepository::new(db.pool.clone());
    let prod_err: CoreError = product_repo
        .find_by_id_without_transaction(ProductId::new(bad_prod_id).expect("pid"))
        .await
        .expect_err("untrimmed name_jp must fail");
    assert_eq!(prod_err.error_code(), ErrorCode::DataIntegrityError);

    // 2. UTC（Z）日時と時刻逆転を持つ honey_product_variants 行
    let bad_var_id: i64 = tx_manager
        .execute_write(
            "TestSeedBadVariant",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let id: i64 = sqlx::query_scalar(
                        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
                         VALUES (1, ?, '2026-12-22T00:00:00.000Z', '2026-12-22T00:00:00.000+09:00') \
                         RETURNING id",
                    )
                    .bind(bad_prod_id)
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(id))
                })
            },
        )
        .await
        .expect("seed bad variant")
        .value;

    let variant_repo: VariantRepository = VariantRepository::new(db.pool.clone());
    let var_err: CoreError = variant_repo
        .find_by_id_without_transaction(VariantId::new(bad_var_id).expect("vid"))
        .await
        .expect_err("non-JST timestamp must fail");
    assert_eq!(var_err.error_code(), ErrorCode::DataIntegrityError);

    // 3. NFD 文字列を含む honey_bottle_product_snapshots 行
    let bad_bottle_id: i64 = tx_manager
        .execute_write(
            "TestSeedBadSnapshot",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let ts: &str = "2026-12-22T00:00:00.000+09:00";
                    let bid: i64 = sqlx::query_scalar(
                        "INSERT INTO honey_bottles \
                         (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
                         VALUES (1, ?, ?, 1, ?, ?) RETURNING id",
                    )
                    .bind(bad_prod_id)
                    .bind(bad_var_id)
                    .bind(ts)
                    .bind(ts)
                    .fetch_one(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;

                    // NFD（か + 結合濁点 U+3099）を未正規化のまま保存
                    sqlx::query(
                        "INSERT INTO honey_bottle_product_snapshots \
                         (honey_bottle_id, name_jp, updated_at) VALUES (?, ?, ?)",
                    )
                    .bind(bid)
                    .bind("か\u{3099}")
                    .bind(ts)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(bid))
                })
            },
        )
        .await
        .expect("seed bad snapshot")
        .value;

    let bottle_repo: HoneyBottleRepository = HoneyBottleRepository::new(db.pool.clone());
    let snap_err: CoreError = bottle_repo
        .find_by_id_without_transaction(HoneyBottleId::new(bad_bottle_id).expect("bid"))
        .await
        .expect_err("NFD snapshot name_jp must fail");
    assert_eq!(snap_err.error_code(), ErrorCode::DataIntegrityError);
}

/// idempotency_keys の破損 JSON や大文字 hex フィンガープリントを自動修復せず DataIntegrityError で拒否すること
#[tokio::test]
async fn rejects_corrupted_idempotency_response_json_and_fingerprint_without_repair() {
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

    seed_user(&tx_manager, 1, "alice").await;
    let alice: UserId = UserId::new(1).expect("alice");
    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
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
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("variant");

    // 1. response_json が破損している冪等性レコード
    let req_corrupt_json: RequestId = RequestId::new_v4();
    let cmd_corrupt_json: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_corrupt_json,
        variant.variant.id(),
        NonZeroU32::new(1).expect("qty 1"),
        PurchaseInfo::default(),
    );
    let fp_hex: String = cmd_corrupt_json
        .canonical_fingerprint_v1()
        .expect("fp")
        .as_str()
        .to_string();
    let req_str_1: String = req_corrupt_json.to_hyphenated_lower();
    tx_manager
        .execute_write(
            "TestSeedCorruptIdemJson",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let seq = wtx.ensure_commit_seq().await?;
                    sqlx::query(
                        "INSERT INTO idempotency_keys \
                         (owner_user_id, request_id, operation_name, fingerprint_version, \
                          command_fingerprint, response_json, commit_seq, created_at) \
                         VALUES (1, ?, 'CreateHoneyBottles', 1, ?, '{broken-json', ?, '2026-12-22T00:00:00.000+09:00')",
                    )
                    .bind(&req_str_1)
                    .bind(&fp_hex)
                    .bind(seq.to_db_i64()?)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed corrupt idem json");

    let err_json: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        cmd_corrupt_json,
    )
    .await
    .expect_err("corrupt response_json must fail");
    assert_eq!(err_json.error_code(), ErrorCode::DataIntegrityError);

    // 2. command_fingerprint が大文字 hex の破損レコード
    let req_upper_fp: RequestId = RequestId::new_v4();
    let req_str_2: String = req_upper_fp.to_hyphenated_lower();
    let upper_fp: String = "A".repeat(64);
    tx_manager
        .execute_write(
            "TestSeedCorruptIdemFp",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let seq = wtx.ensure_commit_seq().await?;
                    sqlx::query(
                        "INSERT INTO idempotency_keys \
                         (owner_user_id, request_id, operation_name, fingerprint_version, \
                          command_fingerprint, response_json, commit_seq, created_at) \
                         VALUES (1, ?, 'CreateHoneyBottles', 1, ?, '{\"bottles\":[]}', ?, '2026-12-22T00:00:00.000+09:00')",
                    )
                    .bind(&req_str_2)
                    .bind(&upper_fp)
                    .bind(seq.to_db_i64()?)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed corrupt idem fp");

    let err_fp: CoreError = execute_create_honey_bottles(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateHoneyBottlesCommand::new(
            req_upper_fp,
            variant.variant.id(),
            NonZeroU32::new(1).expect("qty 1"),
            PurchaseInfo::default(),
        ),
    )
    .await
    .expect_err("uppercase fingerprint must fail");
    assert_eq!(err_fp.error_code(), ErrorCode::DataIntegrityError);
}

/// 有効な JSON であっても保存済みボトル本数が要求本数と一致しない idempotency_keys を DataIntegrityError で拒否し再作成しないこと
#[tokio::test]
async fn rejects_idempotency_response_with_mismatched_bottle_count_without_recreating() {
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

    seed_user(&tx_manager, 1, "alice").await;
    let alice: UserId = UserId::new(1).expect("alice");
    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("本数不整合テスト蜜").expect("name"),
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
        alice,
        LogContext::empty(),
        CreateVariantCommand::new(product.product.id(), None, None, None, None),
    )
    .await
    .expect("variant");

    // 要求本数 2 に対し、有効 JSON だが空配列 {"bottles":[]} が保存された破損レコードを投入。
    let req_id: RequestId = RequestId::new_v4();
    let cmd: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
        req_id,
        variant.variant.id(),
        NonZeroU32::new(2).expect("qty 2"),
        PurchaseInfo::default(),
    );
    let fp_hex: String = cmd
        .canonical_fingerprint_v1()
        .expect("fp")
        .as_str()
        .to_string();
    let req_str: String = req_id.to_hyphenated_lower();
    tx_manager
        .execute_write(
            "TestSeedMismatchedCountIdem",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let seq = wtx.ensure_commit_seq().await?;
                    sqlx::query(
                        "INSERT INTO idempotency_keys \
                         (owner_user_id, request_id, operation_name, fingerprint_version, \
                          command_fingerprint, response_json, commit_seq, created_at) \
                         VALUES (1, ?, 'CreateHoneyBottles', 1, ?, '{\"bottles\":[]}', ?, '2026-12-22T00:00:00.000+09:00')",
                    )
                    .bind(&req_str)
                    .bind(&fp_hex)
                    .bind(seq.to_db_i64()?)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed mismatched count idem");

    let err: CoreError =
        execute_create_honey_bottles(Arc::clone(&tx_manager), alice, LogContext::empty(), cmd)
            .await
            .expect_err("mismatched bottle count in stored response must fail");
    assert_eq!(err.error_code(), ErrorCode::DataIntegrityError);

    let bottle_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM honey_bottles")
        .fetch_one(&db.pool)
        .await
        .expect("count bottles");
    assert_eq!(bottle_count, 0);
}

/// list_owned_variants_for_product が破損 Variant 行で DataIntegrityError を返し operation.failed を記録すること
#[tokio::test]
async fn list_owned_variants_records_operation_failed_on_corrupted_variant_row() {
    use v2_core::logging::{EventEnvelope, LogEvent};
    use v2_core::use_case::list_owned_variants_for_product;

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
    let alice: UserId = UserId::new(1).expect("alice");
    let product: CreateProductOutput = execute_create_product(
        Arc::clone(&tx_manager),
        alice,
        LogContext::empty(),
        CreateProductCommand::new(
            HoneyProductName::from_input("正常商品").expect("name"),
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
    let pid: i64 = product.product.id().as_i64();

    // 非 +09:00 の不正日時を持つ破損 Variant 行を投入。
    tx_manager
        .execute_write(
            "TestSeedCorruptedVariantTimestamp",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
                         VALUES (1, ?, '2026-12-22T00:00:00.000Z', '2026-12-22T00:00:00.000+09:00')",
                    )
                    .bind(pid)
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("seed corrupted variant");

    let err: CoreError = list_owned_variants_for_product(
        &tx_manager,
        alice,
        LogContext::empty(),
        product.product.id(),
    )
    .await
    .expect_err("corrupted variant must fail");
    assert_eq!(err.error_code(), ErrorCode::DataIntegrityError);

    let events: Vec<EventEnvelope> = logger.snapshot();
    assert!(events.iter().any(|ev| matches!(
        &ev.body,
        LogEvent::OperationFailed(p)
            if p.operation_name == "ListVariants"
                && p.error_code == ErrorCode::DataIntegrityError
    )));
}
