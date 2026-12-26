//! Phase 5 Layer 4 HTTP API 結合テスト（T-06 / T-12 / T-13 / T-14 / 所有権 404 隠蔽 / 3 層バリデーション / 並行実行）。

mod common;

use actix_web::http::header::{CONTENT_TYPE, HOST, ORIGIN};
use actix_web::http::StatusCode;
use actix_web::{test, App};
use common::{V2TestClient, V2TestEnv};
use common_type::v2::bottle::{
    V2BottleDetailResponse, V2BottleListResponse, V2BottleStateTransitionResponse,
    V2CreateHoneyBottlesResponse,
};
use common_type::v2::common::V2ErrorResponse;
use common_type::v2::product::{
    V2ProductListResponse, V2ProductResponse, V2VariantListResponse, V2VariantResponse,
};
use futures_util::future::join_all;
use serde_json::json;
use server::v2::middleware::X_REQUEST_ID_HEADER;
use server::v2::{configure_v2_routes, V2_API_PREFIX};
use std::collections::HashSet;
use uuid::Uuid;
use v2_core::error::{CoreError, ErrorCode};
use v2_core::logging::journal::{JournalReader, JournalRecord};
use v2_core::logging::{EventEnvelope, LogContext, LogEvent};
use v2_core::persistence::{WriteAction, WriteTransaction};

macro_rules! login_client {
    ($app:expr, $username:expr, $password:expr) => {{
        let mut client: V2TestClient =
            V2TestClient::new("localhost:8080", "http://localhost:8080");
        let res = test::call_service(
            &$app,
            client
                .post_json(
                    &format!("{V2_API_PREFIX}/auth/login"),
                    &json!({ "username": $username, "password": $password }),
                )
                .to_request(),
        )
        .await;
        assert_eq!(
            res.status(),
            StatusCode::OK,
            "login for {} must succeed",
            $username
        );
        client
            .capture_session_cookie(res.response())
            .expect("v2 session cookie issued");
        client
    }};
}

/// [T-12] Product・Variant・CreateHoneyBottles の E2E 作成、独立 Snapshot 維持、RecoveryJournal 整合を検証すること
#[actix_web::test]
async fn product_variant_and_create_honey_bottles_end_to_end_with_independent_snapshots() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw-alice", Some("アリス"), None)
        .await;
    env.insert_beekeeper(10, 1, "松本養蜂場").await;
    env.insert_flower(100, 1, "アカシア").await;
    env.insert_flower(101, 1, "レンゲ").await;

    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;

    let alice: V2TestClient = login_client!(app, "alice", "pw-alice");

    // 1. POST /products (201 Created)
    let create_prod_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/products"),
                &json!({
                    "name_jp": "  信州アカシア  ",
                    "name_en": "Shinshu Acacia",
                    "beekeeper_id": 10,
                    "honey_type": "単花蜜",
                    "origin_country": "日本",
                    "origin_region": "長野県",
                    "origin_city": "松本市",
                    "flower_ids": [101, 100, 100],
                    "note": "2026年採蜜ロット"
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(create_prod_res.status(), StatusCode::CREATED);
    let product: V2ProductResponse = test::read_body_json(create_prod_res).await;
    assert_eq!(product.name_jp, "信州アカシア");
    assert_eq!(product.origin_city.as_deref(), Some("松本市"));
    assert_eq!(product.flower_ids, vec![100, 101]);

    // 2. GET /products & GET /products/{id}
    let list_prod_res = test::call_service(
        &app,
        alice.get(&format!("{V2_API_PREFIX}/products")).to_request(),
    )
    .await;
    assert_eq!(list_prod_res.status(), StatusCode::OK);
    let prod_list: V2ProductListResponse = test::read_body_json(list_prod_res).await;
    assert_eq!(prod_list.products.len(), 1);
    assert_eq!(prod_list.products[0].id, product.id);

    let get_prod_res = test::call_service(
        &app,
        alice
            .get(&format!("{V2_API_PREFIX}/products/{}", product.id))
            .to_request(),
    )
    .await;
    assert_eq!(get_prod_res.status(), StatusCode::OK);
    let fetched_prod: V2ProductResponse = test::read_body_json(get_prod_res).await;
    assert_eq!(fetched_prod, product);

    // 3. POST /products/{id}/variants & GET /products/{id}/variants
    let create_var_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/products/{}/variants", product.id),
                &json!({
                    "variant_label": "300g 瓶",
                    "harvest_year": 2026,
                    "volume_grams": 300,
                    "note": "初回瓶詰め"
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(create_var_res.status(), StatusCode::CREATED);
    let variant: V2VariantResponse = test::read_body_json(create_var_res).await;
    assert_eq!(variant.product_id, product.id);
    assert_eq!(variant.harvest_year, Some(2026));
    assert_eq!(variant.volume_grams, Some(300));

    let list_var_res = test::call_service(
        &app,
        alice
            .get(&format!("{V2_API_PREFIX}/products/{}/variants", product.id))
            .to_request(),
    )
    .await;
    assert_eq!(list_var_res.status(), StatusCode::OK);
    let var_list: V2VariantListResponse = test::read_body_json(list_var_res).await;
    assert_eq!(var_list.variants, vec![variant.clone()]);

    // 4. POST /bottles (quantity=3 -> 201 Created)
    let req_uuid: String = Uuid::new_v4().to_string();
    let create_bottles_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": req_uuid,
                    "variant_id": variant.id,
                    "quantity": 3,
                    "purchase": {
                        "purchased_on": "2026-12-20",
                        "purchase_place": "  松本道の駅  "
                    }
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(create_bottles_res.status(), StatusCode::CREATED);
    let created: V2CreateHoneyBottlesResponse = test::read_body_json(create_bottles_res).await;
    assert_eq!(created.request_id, req_uuid);
    assert!(!created.replayed);
    assert_eq!(created.bottles.len(), 3);
    assert_eq!(created.bottles[0].display_management_number, "U1-000001");
    assert_eq!(created.bottles[1].display_management_number, "U1-000002");
    assert_eq!(created.bottles[2].display_management_number, "U1-000003");

    // 5. マスター側を後から改変しても、既存ボトルの Snapshot・花構成が独立維持されること。
    let product_id_raw: i64 = product.id;
    env.state
        .transaction_manager()
        .execute_write(
            "TestMutateProductAfterBottle",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query("UPDATE honey_products SET name_jp = '改名後商品' WHERE id = ?")
                        .bind(product_id_raw)
                        .execute(wtx.conn())
                        .await
                        .map_err(CoreError::from_sqlx)?;
                    sqlx::query("DELETE FROM honey_product_flowers WHERE product_id = ?")
                        .bind(product_id_raw)
                        .execute(wtx.conn())
                        .await
                        .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("mutate product");

    let list_bottles_res = test::call_service(
        &app,
        alice.get(&format!("{V2_API_PREFIX}/bottles")).to_request(),
    )
    .await;
    assert_eq!(list_bottles_res.status(), StatusCode::OK);
    let bottle_list: V2BottleListResponse = test::read_body_json(list_bottles_res).await;
    assert_eq!(bottle_list.bottles.len(), 3);

    for item in &created.bottles {
        let get_bottle_res = test::call_service(
            &app,
            alice
                .get(&format!("{V2_API_PREFIX}/bottles/{}", item.id))
                .to_request(),
        )
        .await;
        assert_eq!(get_bottle_res.status(), StatusCode::OK);
        let detail: V2BottleDetailResponse = test::read_body_json(get_bottle_res).await;
        assert_eq!(detail.status, "active");
        assert_eq!(detail.purchase.purchased_on.as_deref(), Some("2026-12-20"));
        assert_eq!(detail.purchase.purchase_place.as_deref(), Some("松本道の駅"));
        assert_eq!(detail.product_snapshot.name_jp, "信州アカシア");
        assert_eq!(
            detail.product_snapshot.beekeeper_name_jp.as_deref(),
            Some("松本養蜂場")
        );
        assert_eq!(detail.product_snapshot.origin_city.as_deref(), Some("松本市"));
        assert_eq!(detail.product_snapshot.flower_ids, vec![100, 101]);
    }

    // 6. 実ファイル RecoveryJournal が破損ゼロで、CreateHoneyBottles の operation.accepted と
    //    transaction.prepared が同一 commit_seq / transaction_id で記録されていること。
    let records: Vec<JournalRecord> =
        JournalReader::new(&env.journal_dir)
            .read_all_strict()
            .expect("strict journal read");
    let accepted = records
        .iter()
        .find(|r| {
            matches!(
                &r.envelope.body,
                LogEvent::OperationAccepted(p) if p.operation_name == "CreateHoneyBottles"
            )
        })
        .expect("operation.accepted in journal");
    let prepared = records
        .iter()
        .find(|r| {
            matches!(
                &r.envelope.body,
                LogEvent::TransactionPrepared(p)
                    if p.provisional_commit_seq.as_u64() == created.commit_seq
            )
        })
        .expect("transaction.prepared in journal");
    assert_eq!(
        accepted.envelope.context.transaction_id,
        prepared.envelope.context.transaction_id
    );
}

/// [T-12 / 3層バリデーション] quantity=0・11・不正 UUID・時刻付き購入日・未知フィールドを Presentation 層で 400 拒否し、quantity=10 を受理すること
#[actix_web::test]
async fn create_honey_bottles_rejects_quantity_zero_and_over_ten_at_presentation_layer_with_bad_request(
) {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;
    let alice: V2TestClient = login_client!(app, "alice", "pw");

    // マスター作成
    let prod_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/products"),
                &json!({ "name_jp": "百花蜜" }),
            )
            .to_request(),
    )
    .await;
    let prod: V2ProductResponse = test::read_body_json(prod_res).await;
    let var_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
                &json!({}),
            )
            .to_request(),
    )
    .await;
    let var: V2VariantResponse = test::read_body_json(var_res).await;

    // 1. quantity = 0 -> 400 Bad Request
    let res_zero = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": var.id,
                    "quantity": 0
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_zero.status(), StatusCode::BAD_REQUEST);
    let err_zero: V2ErrorResponse = test::read_body_json(res_zero).await;
    assert_eq!(err_zero.error_code, "DTO_VALIDATION_ERROR");
    assert_eq!(err_zero.validation_code, "QUANTITY_MUST_BE_POSITIVE");
    assert_eq!(err_zero.field.as_deref(), Some("quantity"));

    // 2. quantity = 11 -> 400 Bad Request
    let res_11 = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": var.id,
                    "quantity": 11
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_11.status(), StatusCode::BAD_REQUEST);
    let req_id_11: String = res_11
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let err_11: V2ErrorResponse = test::read_body_json(res_11).await;
    assert_eq!(err_11.error_code, "DTO_VALIDATION_ERROR");
    assert_eq!(err_11.validation_code, "QUANTITY_TOO_LARGE");
    assert_eq!(err_11.field.as_deref(), Some("quantity"));

    // request.received -> request.rejected が同一 http_request_id で記録されること
    let logger = env.memory_logger.as_ref().expect("memory logger");
    let events_11: Vec<EventEnvelope> = logger
        .snapshot()
        .into_iter()
        .filter(|e| e.context.http_request_id.as_deref() == Some(req_id_11.as_str()))
        .collect();
    assert_eq!(events_11.len(), 2);
    assert!(matches!(events_11[0].body, LogEvent::RequestReceived(_)));
    assert!(matches!(
        &events_11[1].body,
        LogEvent::RequestRejected(p) if p.validation_code == "QUANTITY_TOO_LARGE"
    ));

    // 3. 不正 UUID / 時刻混入購入日 / 未知フィールド -> すべて 400 Bad Request（生入力非エコー）
    let secret_marker: &str = "SENSITIVE_INPUT_MARKER_999";
    let res_bad_uuid = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": secret_marker,
                    "variant_id": var.id,
                    "quantity": 1
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_bad_uuid.status(), StatusCode::BAD_REQUEST);
    let body_bad_uuid: String =
        String::from_utf8(test::read_body(res_bad_uuid).await.to_vec()).expect("utf8");
    assert!(!body_bad_uuid.contains(secret_marker));

    let res_bad_date = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": var.id,
                    "quantity": 1,
                    "purchase": {
                        "purchased_on": "2026-12-20T10:00:00+09:00"
                    }
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_bad_date.status(), StatusCode::BAD_REQUEST);
    let err_date: V2ErrorResponse = test::read_body_json(res_bad_date).await;
    assert_eq!(err_date.field.as_deref(), Some("purchase.purchased_on"));

    let res_unknown = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": var.id,
                    "quantity": 1,
                    "unexpected": true
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_unknown.status(), StatusCode::BAD_REQUEST);
    let err_unknown: V2ErrorResponse = test::read_body_json(res_unknown).await;
    assert_eq!(err_unknown.validation_code, "UNKNOWN_FIELD");

    // 4. quantity = 10（上限ちょうど）-> 201 Created で 10 本作成
    let res_10 = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": var.id,
                    "quantity": 10
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_10.status(), StatusCode::CREATED);
    let created_10: V2CreateHoneyBottlesResponse = test::read_body_json(res_10).await;
    assert_eq!(created_10.bottles.len(), 10);
    assert_eq!(created_10.bottles[9].display_management_number, "U1-000010");
}

/// [T-13] 同一 RequestId・JSON キー順/空白違いでの冪等リプレイが 200 OK・CommitSeq 不変となり、異 Command が 409 Conflict となること
#[actix_web::test]
async fn create_honey_bottles_idempotency_replay_returns_200_and_conflict_returns_409() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;
    let alice: V2TestClient = login_client!(app, "alice", "pw");

    let prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "リンゴ蜜" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
                    &json!({}),
                )
                .to_request(),
        )
        .await,
    )
    .await;

    let req_uuid: String = Uuid::new_v4().to_string();
    // 初回送信（生 JSON でキー順・前後空白を指定）
    let raw_first: String = format!(
        r#"{{"request_id":"{req_uuid}","variant_id":{},"quantity":2,"purchase":{{"purchased_on":"2026-12-20","purchase_place":"  道の駅  "}}}}"#,
        var.id
    );
    let first_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("{V2_API_PREFIX}/bottles"))
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(alice.cookie.clone().expect("cookie"))
            .set_payload(raw_first)
            .to_request(),
    )
    .await;
    assert_eq!(first_res.status(), StatusCode::CREATED);
    let first: V2CreateHoneyBottlesResponse = test::read_body_json(first_res).await;
    assert!(!first.replayed);

    // 2 回目（JSON キー順と空白が異なるが正規化後 Command が完全一致）-> 200 OK リプレイ
    let raw_replay: String = format!(
        r#"{{ "purchase": {{ "purchase_place": "道の駅", "purchased_on": "2026-12-20" }}, "quantity": 2, "variant_id": {}, "request_id": "{req_uuid}" }}"#,
        var.id
    );
    let replay_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("{V2_API_PREFIX}/bottles"))
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(alice.cookie.clone().expect("cookie"))
            .set_payload(raw_replay)
            .to_request(),
    )
    .await;
    assert_eq!(replay_res.status(), StatusCode::OK);
    let replayed: V2CreateHoneyBottlesResponse = test::read_body_json(replay_res).await;
    assert!(replayed.replayed);
    assert_eq!(replayed.commit_seq, first.commit_seq);
    assert_eq!(replayed.bottles, first.bottles);

    // operation.replayed イベントが記録されていること
    let logger = env.memory_logger.as_ref().expect("memory logger");
    assert!(logger.snapshot().iter().any(|e| matches!(
        &e.body,
        LogEvent::OperationReplayed(p)
            if p.operation_name == "CreateHoneyBottles"
                && p.original_commit_seq.as_u64() == first.commit_seq
    )));

    // 3 回目（同一 request_id で quantity が異なる）-> 409 Conflict
    let conflict_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": req_uuid,
                    "variant_id": var.id,
                    "quantity": 3,
                    "purchase": {
                        "purchased_on": "2026-12-20",
                        "purchase_place": "道の駅"
                    }
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(conflict_res.status(), StatusCode::CONFLICT);
    let err: V2ErrorResponse = test::read_body_json(conflict_res).await;
    assert_eq!(err.error_code, "CONFLICT_ERROR");
    assert_eq!(err.validation_code, "IDEMPOTENCY_CONFLICT");
    assert_eq!(err.field.as_deref(), Some("request_id"));
}

/// [T-06 / T-14] Archive/Restore の無変更冪等、Archived 編集 409、管理番号重複 409・大小区別・別ユーザー許容・複数 NULL を HTTP 経由で検証すること
#[actix_web::test]
async fn archive_restore_idempotent_no_change_and_management_number_uniqueness_via_http() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw-a", None, None)
        .await;
    env.insert_user(2, "bob", "bob@example.com", "pw-b", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;

    let alice: V2TestClient = login_client!(app, "alice", "pw-a");
    let bob: V2TestClient = login_client!(app, "bob", "pw-b");

    // アリス 2 本、ボブ 1 本作成
    let alice_prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "アリス蜜" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let alice_var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", alice_prod.id),
                    &json!({}),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let alice_bottles: V2CreateHoneyBottlesResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/bottles"),
                    &json!({
                        "request_id": Uuid::new_v4().to_string(),
                        "variant_id": alice_var.id,
                        "quantity": 2
                    }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let b1: i64 = alice_bottles.bottles[0].id;
    let b2: i64 = alice_bottles.bottles[1].id;

    let bob_prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            bob.post_json(
                &format!("{V2_API_PREFIX}/products"),
                &json!({ "name_jp": "ボブ蜜" }),
            )
            .to_request(),
        )
        .await,
    )
    .await;
    let bob_var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            bob.post_json(
                &format!("{V2_API_PREFIX}/products/{}/variants", bob_prod.id),
                &json!({}),
            )
            .to_request(),
        )
        .await,
    )
    .await;
    let bob_bottles: V2CreateHoneyBottlesResponse = test::read_body_json(
        test::call_service(
            &app,
            bob.post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": bob_var.id,
                    "quantity": 1
                }),
            )
            .to_request(),
        )
        .await,
    )
    .await;
    let bob_b1: i64 = bob_bottles.bottles[0].id;

    // Active への Restore -> changed=false, commit_seq=None
    env.clock.advance_seconds(60);
    let noop_restore: V2BottleStateTransitionResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/{b1}/restore"))
                .to_request(),
        )
        .await,
    )
    .await;
    assert!(!noop_restore.changed);
    assert!(noop_restore.commit_seq.is_none());

    // Archive -> changed=true
    env.clock.advance_seconds(60);
    let archived: V2BottleStateTransitionResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/{b1}/archive"))
                .to_request(),
        )
        .await,
    )
    .await;
    assert!(archived.changed);
    assert!(archived.commit_seq.is_some());
    assert_eq!(archived.bottle.status, "archived");

    // 再 Archive -> 無変更冪等（updated_at・commit_seq 不変）
    env.clock.advance_seconds(60);
    let noop_archive: V2BottleStateTransitionResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/{b1}/archive"))
                .to_request(),
        )
        .await,
    )
    .await;
    assert!(!noop_archive.changed);
    assert!(noop_archive.commit_seq.is_none());
    assert_eq!(noop_archive.bottle.updated_at, archived.bottle.updated_at);

    // Archived 中の管理番号編集 -> 409 Conflict (ARCHIVED_BOTTLE_IMMUTABLE)
    let archived_edit_res = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b1}/management-number"),
                &json!({ "user_management_number": "M-01" }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(archived_edit_res.status(), StatusCode::CONFLICT);
    let archived_err: V2ErrorResponse = test::read_body_json(archived_edit_res).await;
    assert_eq!(archived_err.error_code, "CONFLICT_ERROR");
    assert_eq!(archived_err.validation_code, "ARCHIVED_BOTTLE_IMMUTABLE");

    // Restore -> Active
    env.clock.advance_seconds(60);
    let restored: V2BottleStateTransitionResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/{b1}/restore"))
                .to_request(),
        )
        .await,
    )
    .await;
    assert!(restored.changed);
    assert_eq!(restored.bottle.status, "active");

    // 管理番号 "M-01" 設定
    env.clock.advance_seconds(10);
    let set_b1: V2BottleStateTransitionResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .patch_json(
                    &format!("{V2_API_PREFIX}/bottles/{b1}/management-number"),
                    &json!({ "user_management_number": "  M-01  " }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    assert!(set_b1.changed);
    assert_eq!(
        set_b1.bottle.user_management_number.as_deref(),
        Some("M-01")
    );

    // キー省略 {} は意図しない管理番号解除を防ぐため 400 Bad Request となり、既存の "M-01" が消えないこと
    let omitted_res = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b1}/management-number"),
                &json!({}),
            )
            .to_request(),
    )
    .await;
    assert_eq!(omitted_res.status(), StatusCode::BAD_REQUEST);
    let after_omitted: V2BottleDetailResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .get(&format!("{V2_API_PREFIX}/bottles/{b1}"))
                .to_request(),
        )
        .await,
    )
    .await;
    assert_eq!(
        after_omitted.user_management_number.as_deref(),
        Some("M-01")
    );

    // 同一値再設定 -> 無変更冪等
    env.clock.advance_seconds(10);
    let same_b1: V2BottleStateTransitionResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .patch_json(
                    &format!("{V2_API_PREFIX}/bottles/{b1}/management-number"),
                    &json!({ "user_management_number": "M-01" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    assert!(!same_b1.changed);
    assert!(same_b1.commit_seq.is_none());

    // 同一ユーザー別ボトルへ "M-01" 重複 -> 409 Conflict（内部 SQLite 文言を露出しない）
    let dup_res = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b2}/management-number"),
                &json!({ "user_management_number": "M-01" }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(dup_res.status(), StatusCode::CONFLICT);
    let dup_err: V2ErrorResponse = test::read_body_json(dup_res).await;
    assert_eq!(dup_err.error_code, "CONFLICT_ERROR");
    assert_eq!(dup_err.validation_code, "DUPLICATE_USER_MANAGEMENT_NUMBER");
    assert_eq!(dup_err.field.as_deref(), Some("user_management_number"));
    assert!(!dup_err.message.contains("UNIQUE"));
    assert!(!dup_err.message.contains("honey_bottles"));

    // 大文字/小文字区別で "m-01" は許容
    let lower_res = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b2}/management-number"),
                &json!({ "user_management_number": "m-01" }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(lower_res.status(), StatusCode::OK);

    // 別ユーザー（ボブ）は同じ "M-01" を設定可能
    let bob_res = test::call_service(
        &app,
        bob.patch_json(
            &format!("{V2_API_PREFIX}/bottles/{bob_b1}/management-number"),
            &json!({ "user_management_number": "M-01" }),
        )
        .to_request(),
    )
    .await;
    assert_eq!(bob_res.status(), StatusCode::OK);

    // null で解除（複数 NULL 許容）
    let clear1 = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b1}/management-number"),
                &json!({ "user_management_number": null }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(clear1.status(), StatusCode::OK);
    let clear2 = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b2}/management-number"),
                &json!({ "user_management_number": null }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(clear2.status(), StatusCode::OK);

    // 空白のみ管理番号 -> 400 Bad Request
    let blank_res = test::call_service(
        &app,
        alice
            .patch_json(
                &format!("{V2_API_PREFIX}/bottles/{b1}/management-number"),
                &json!({ "user_management_number": "   " }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(blank_res.status(), StatusCode::BAD_REQUEST);
}

/// 他ユーザー所有リソースへの全操作が不在 ID と同一の 404 Not Found を返し、運用ログへ OWNERSHIP_MISMATCH を記録すること
#[actix_web::test]
async fn cross_user_resource_access_returns_404_not_found_while_logging_ownership_mismatch() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw-a", None, None)
        .await;
    env.insert_user(2, "bob", "bob@example.com", "pw-b", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;

    let alice: V2TestClient = login_client!(app, "alice", "pw-a");
    let bob: V2TestClient = login_client!(app, "bob", "pw-b");

    let prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "アリス専用" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
                    &json!({}),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let created: V2CreateHoneyBottlesResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/bottles"),
                    &json!({
                        "request_id": Uuid::new_v4().to_string(),
                        "variant_id": var.id,
                        "quantity": 1
                    }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let bottle_id: i64 = created.bottles[0].id;

    // 存在しない ID と他ユーザー所有 ID の応答が完全に一致することを確認するヘルパー
    let cross_and_missing = vec![
        bob.get(&format!("{V2_API_PREFIX}/products/{}", prod.id))
            .to_request(),
        bob.get(&format!("{V2_API_PREFIX}/products/999999"))
            .to_request(),
        bob.get(&format!("{V2_API_PREFIX}/products/{}/variants", prod.id))
            .to_request(),
        bob.post_json(
            &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
            &json!({}),
        )
        .to_request(),
        bob.post_json(
            &format!("{V2_API_PREFIX}/bottles"),
            &json!({
                "request_id": Uuid::new_v4().to_string(),
                "variant_id": var.id,
                "quantity": 1
            }),
        )
        .to_request(),
        bob.get(&format!("{V2_API_PREFIX}/bottles/{bottle_id}"))
            .to_request(),
        bob.get(&format!("{V2_API_PREFIX}/bottles/999999"))
            .to_request(),
        bob.patch_json(
            &format!("{V2_API_PREFIX}/bottles/{bottle_id}/management-number"),
            &json!({ "user_management_number": "HACK" }),
        )
        .to_request(),
        bob.post_empty(&format!("{V2_API_PREFIX}/bottles/{bottle_id}/archive"))
            .to_request(),
        bob.post_empty(&format!("{V2_API_PREFIX}/bottles/{bottle_id}/restore"))
            .to_request(),
    ];

    for req in cross_and_missing {
        let res = test::call_service(&app, req).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let err: V2ErrorResponse = test::read_body_json(res).await;
        assert_eq!(err.error_code, "NOT_FOUND_ERROR");
        assert_eq!(err.validation_code, "RESOURCE_NOT_FOUND");
        assert_eq!(err.message, "Resource not found");
    }

    // サーバー側の OperationLogger には OWNERSHIP_MISMATCH が記録されていること。
    let logger = env.memory_logger.as_ref().expect("memory logger");
    let ownership_failures: usize = logger
        .snapshot()
        .iter()
        .filter(|e| {
            matches!(
                &e.body,
                LogEvent::OperationFailed(p)
                    if p.error_code == ErrorCode::AuthorizationError
                        && p.reason == "OWNERSHIP_MISMATCH"
            )
        })
        .count();
    assert_eq!(ownership_failures, 8);
}

/// Phase 5 エンドポイントで未認証 401・Origin 不正 403・退会済みユーザー 401＋Cookie 掃除が維持されること
#[actix_web::test]
async fn auth_csrf_and_expired_user_enforcement_on_phase5_endpoints() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;

    let anon: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    assert_eq!(
        test::call_service(&app, anon.get(&format!("{V2_API_PREFIX}/products")).to_request())
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        test::call_service(
            &app,
            anon.post_json(&format!("{V2_API_PREFIX}/products"), &json!({ "name_jp": "x" }))
                .to_request()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    let alice: V2TestClient = login_client!(app, "alice", "pw");
    // Origin 不正 -> 403 Forbidden
    let bad_origin_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("{V2_API_PREFIX}/products"))
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "https://evil.example"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(alice.cookie.clone().expect("cookie"))
            .set_payload(r#"{"name_jp":"x"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(bad_origin_res.status(), StatusCode::FORBIDDEN);

    // 退会後に POST /products -> 401 Unauthorized かつセッション掃除
    env.state
        .transaction_manager()
        .execute_write(
            "TestTerminateUser",
            LogContext::empty(),
            |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    sqlx::query(
                        "UPDATE users SET terminated_at = '2026-12-18T01:00:00.000+09:00' WHERE id = 1",
                    )
                    .execute(wtx.conn())
                    .await
                    .map_err(CoreError::from_sqlx)?;
                    Ok(WriteAction::Commit(()))
                })
            },
        )
        .await
        .expect("terminate alice");

    let expired_res = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/products"),
                &json!({ "name_jp": "退会後作成試行" }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(expired_res.status(), StatusCode::UNAUTHORIZED);
}

/// [T-13] 並列 HTTP リクエストでも同一 RequestId の冪等リプレイと別 RequestId の連番連続採番が崩れないこと
#[actix_web::test]
async fn concurrent_http_requests_preserve_idempotency_and_unique_serial_numbers() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;
    let alice: V2TestClient = login_client!(app, "alice", "pw");

    let prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "並列テスト蜜" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
                    &json!({}),
                )
                .to_request(),
        )
        .await,
    )
    .await;

    // 1. 同一 RequestId での 4 並列 HTTP POST -> 1 件 201、3 件 200（同一 CommitSeq・同一 bottles）
    let shared_req_id: String = Uuid::new_v4().to_string();
    let same_futs = (0..4).map(|_| {
        let req = alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": shared_req_id,
                    "variant_id": var.id,
                    "quantity": 2
                }),
            )
            .to_request();
        test::call_service(&app, req)
    });
    let same_responses = join_all(same_futs).await;

    let mut created_201: usize = 0;
    let mut replayed_200: usize = 0;
    let mut parsed_same: Vec<V2CreateHoneyBottlesResponse> = Vec::new();
    for res in same_responses {
        match res.status() {
            StatusCode::CREATED => created_201 += 1,
            StatusCode::OK => replayed_200 += 1,
            other => panic!("unexpected status {other}"),
        }
        let body: V2CreateHoneyBottlesResponse = test::read_body_json(res).await;
        parsed_same.push(body);
    }
    assert_eq!(created_201, 1);
    assert_eq!(replayed_200, 3);
    let expected_seq: u64 = parsed_same[0].commit_seq;
    let expected_bottles = &parsed_same[0].bottles;
    for body in &parsed_same {
        assert_eq!(body.commit_seq, expected_seq);
        assert_eq!(&body.bottles, expected_bottles);
    }

    // 2. 異なる RequestId での 4 並列 HTTP POST（各 quantity=2）-> 4 件とも 201、連番 3..=10 が重複・欠番なし
    let distinct_futs = (0..4).map(|_| {
        let req = alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": Uuid::new_v4().to_string(),
                    "variant_id": var.id,
                    "quantity": 2
                }),
            )
            .to_request();
        test::call_service(&app, req)
    });
    let distinct_responses = join_all(distinct_futs).await;
    let mut serials: HashSet<u64> = HashSet::new();
    for res in distinct_responses {
        assert_eq!(res.status(), StatusCode::CREATED);
        let body: V2CreateHoneyBottlesResponse = test::read_body_json(res).await;
        assert!(!body.replayed);
        for item in body.bottles {
            assert!(serials.insert(item.serial_number));
        }
    }
    let expected_serials: HashSet<u64> = (3..=10).collect();
    assert_eq!(serials, expected_serials);
}

/// Product・Variant の文字数上限超過・制御文字/NUL・非正 ID・パスパラメータ不正が 400 で拒否され生入力をエコーしないこと
#[actix_web::test]
async fn product_and_variant_validation_bounds_path_ids_and_no_input_echo_via_http() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;
    let alice: V2TestClient = login_client!(app, "alice", "pw");

    // 1. 非正パスパラメータ -> 400 Bad Request（field 名が HTTP パス名と一致すること）
    for (uri, expected_field) in [
        (format!("{V2_API_PREFIX}/products/0"), "product_id"),
        (format!("{V2_API_PREFIX}/products/-1"), "product_id"),
        (format!("{V2_API_PREFIX}/products/0/variants"), "product_id"),
        (format!("{V2_API_PREFIX}/bottles/0"), "bottle_id"),
        (format!("{V2_API_PREFIX}/bottles/-5"), "bottle_id"),
    ] {
        let res = test::call_service(&app, alice.get(&uri).to_request()).await;
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {uri}"
        );
        let err: V2ErrorResponse = test::read_body_json(res).await;
        assert_eq!(err.error_code, "DTO_VALIDATION_ERROR");
        assert_eq!(err.field.as_deref(), Some(expected_field));
    }
    for (req, expected_field) in [
        (
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/0/archive"))
                .to_request(),
            "bottle_id",
        ),
        (
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/-1/restore"))
                .to_request(),
            "bottle_id",
        ),
        (
            alice
                .patch_json(
                    &format!("{V2_API_PREFIX}/bottles/0/management-number"),
                    &json!({ "user_management_number": "M-1" }),
                )
                .to_request(),
            "bottle_id",
        ),
    ] {
        let res = test::call_service(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let err: V2ErrorResponse = test::read_body_json(res).await;
        assert_eq!(err.field.as_deref(), Some(expected_field));
    }

    // 1-b. 非整数および i64 範囲外のパスパラメータも 400 Bad Request（PATH_PARAMETER_INVALID）へ統一され生パスを露出しないこと
    let overflow_id: &str = "99999999999999999999999";
    for (req, raw_token) in [
        (
            alice
                .get(&format!("{V2_API_PREFIX}/bottles/not_a_number"))
                .to_request(),
            "not_a_number",
        ),
        (
            alice
                .get(&format!("{V2_API_PREFIX}/bottles/{overflow_id}"))
                .to_request(),
            overflow_id,
        ),
        (
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/not_a_number/archive"))
                .to_request(),
            "not_a_number",
        ),
        (
            alice
                .post_empty(&format!("{V2_API_PREFIX}/bottles/not_a_number/restore"))
                .to_request(),
            "not_a_number",
        ),
        (
            alice
                .patch_json(
                    &format!("{V2_API_PREFIX}/bottles/not_a_number/management-number"),
                    &json!({ "user_management_number": "M-1" }),
                )
                .to_request(),
            "not_a_number",
        ),
        (
            alice
                .get(&format!("{V2_API_PREFIX}/products/not_a_number"))
                .to_request(),
            "not_a_number",
        ),
        (
            alice
                .get(&format!("{V2_API_PREFIX}/products/{overflow_id}/variants"))
                .to_request(),
            overflow_id,
        ),
        (
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/not_a_number/variants"),
                    &json!({}),
                )
                .to_request(),
            "not_a_number",
        ),
    ] {
        let res = test::call_service(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let raw_body: String =
            String::from_utf8(test::read_body(res).await.to_vec()).expect("utf8");
        assert!(!raw_body.contains(raw_token));
        let err: V2ErrorResponse = serde_json::from_str(&raw_body).expect("parse error response");
        assert_eq!(err.error_code, "DTO_VALIDATION_ERROR");
        assert_eq!(err.validation_code, "PATH_PARAMETER_INVALID");
    }

    // 2. Product の 1025 文字超過・改行・NUL・非正 beekeeper_id / flower_ids -> 400 かつ生入力非エコー
    let secret_long: String = format!("SECRET_MARKER_{}", "あ".repeat(1020));
    let res_long = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/products"),
                &json!({ "name_jp": secret_long }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_long.status(), StatusCode::BAD_REQUEST);
    let body_long: String =
        String::from_utf8(test::read_body(res_long).await.to_vec()).expect("utf8");
    assert!(!body_long.contains("SECRET_MARKER_"));

    for bad_prod in [
        json!({ "name_jp": "改行\nあり" }),
        json!({ "name_jp": "NUL\u{0000}あり" }),
        json!({ "name_jp": "正常", "beekeeper_id": 0 }),
        json!({ "name_jp": "正常", "flower_ids": [0] }),
        json!({ "name_jp": "正常", "note": "x".repeat(10_001) }),
    ] {
        let res = test::call_service(
            &app,
            alice
                .post_json(&format!("{V2_API_PREFIX}/products"), &bad_prod)
                .to_request(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    // 3. Variant の境界値不正（harvest_year=0 / 10000, volume_grams=0, variant_label=257文字）-> 400
    let prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "基準商品" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;

    for bad_var in [
        json!({ "harvest_year": 0 }),
        json!({ "harvest_year": 10000 }),
        json!({ "volume_grams": 0 }),
        json!({ "variant_label": "a".repeat(257) }),
        json!({ "variant_label": "   " }),
    ] {
        let res = test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
                    &bad_var,
                )
                .to_request(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

/// POST /products で不在・他ユーザー所有の beekeeper_id / flower_id を指定すると同一 404 を返し監査ログへ記録されること
#[actix_web::test]
async fn create_product_with_missing_or_foreign_beekeeper_and_flower_returns_404_via_http() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw-a", None, None)
        .await;
    env.insert_user(2, "bob", "bob@example.com", "pw-b", None, None)
        .await;
    env.insert_beekeeper(10, 2, "ボブ養蜂場").await;
    env.insert_flower(20, 2, "ボブの花").await;

    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;
    let alice: V2TestClient = login_client!(app, "alice", "pw-a");

    for body in [
        json!({ "name_jp": "蜜1", "beekeeper_id": 999 }),
        json!({ "name_jp": "蜜2", "beekeeper_id": 10 }),
        json!({ "name_jp": "蜜3", "flower_ids": [999] }),
        json!({ "name_jp": "蜜4", "flower_ids": [20] }),
    ] {
        let res = test::call_service(
            &app,
            alice
                .post_json(&format!("{V2_API_PREFIX}/products"), &body)
                .to_request(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let err: V2ErrorResponse = test::read_body_json(res).await;
        assert_eq!(err.error_code, "NOT_FOUND_ERROR");
        assert_eq!(err.validation_code, "RESOURCE_NOT_FOUND");
    }

    let logger = env.memory_logger.as_ref().expect("memory logger");
    let ownership_count: usize = logger
        .snapshot()
        .iter()
        .filter(|e| {
            matches!(
                &e.body,
                LogEvent::OperationFailed(p)
                    if p.operation_name == "CreateProduct"
                        && p.error_code == ErrorCode::AuthorizationError
                        && p.reason == "OWNERSHIP_MISMATCH"
            )
        })
        .count();
    assert_eq!(ownership_count, 2);
}

/// purchase 省略・null・空オブジェクトが同一 Fingerprint でリプレイでき、別ユーザーの同一 request_id が独立作成されること
#[actix_web::test]
async fn purchase_omitted_null_and_empty_object_share_fingerprint_and_users_do_not_collide() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw-a", None, None)
        .await;
    env.insert_user(2, "bob", "bob@example.com", "pw-b", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;

    let alice: V2TestClient = login_client!(app, "alice", "pw-a");
    let bob: V2TestClient = login_client!(app, "bob", "pw-b");

    let alice_prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "アリス蜜" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let alice_var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", alice_prod.id),
                    &json!({}),
                )
                .to_request(),
        )
        .await,
    )
    .await;

    let bob_prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            bob.post_json(
                &format!("{V2_API_PREFIX}/products"),
                &json!({ "name_jp": "ボブ蜜" }),
            )
            .to_request(),
        )
        .await,
    )
    .await;
    let bob_var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            bob.post_json(
                &format!("{V2_API_PREFIX}/products/{}/variants", bob_prod.id),
                &json!({}),
            )
            .to_request(),
        )
        .await,
    )
    .await;

    let shared_req_id: String = Uuid::new_v4().to_string();

    // 1. アリス：purchase 省略 -> 201 Created
    let res_omitted = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": shared_req_id,
                    "variant_id": alice_var.id,
                    "quantity": 1
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_omitted.status(), StatusCode::CREATED);
    let first: V2CreateHoneyBottlesResponse = test::read_body_json(res_omitted).await;

    // 2. アリス：purchase: null -> 200 OK リプレイ
    let res_null = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": shared_req_id,
                    "variant_id": alice_var.id,
                    "quantity": 1,
                    "purchase": null
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_null.status(), StatusCode::OK);
    let replay_null: V2CreateHoneyBottlesResponse = test::read_body_json(res_null).await;
    assert!(replay_null.replayed);
    assert_eq!(replay_null.commit_seq, first.commit_seq);

    // 3. アリス：purchase: {} -> 200 OK リプレイ
    let res_empty = test::call_service(
        &app,
        alice
            .post_json(
                &format!("{V2_API_PREFIX}/bottles"),
                &json!({
                    "request_id": shared_req_id,
                    "variant_id": alice_var.id,
                    "quantity": 1,
                    "purchase": {}
                }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(res_empty.status(), StatusCode::OK);
    let replay_empty: V2CreateHoneyBottlesResponse = test::read_body_json(res_empty).await;
    assert!(replay_empty.replayed);
    assert_eq!(replay_empty.commit_seq, first.commit_seq);

    // 4. ボブが同じ request_id を使っても独立して 201 Created で作成される
    let bob_res = test::call_service(
        &app,
        bob.post_json(
            &format!("{V2_API_PREFIX}/bottles"),
            &json!({
                "request_id": shared_req_id,
                "variant_id": bob_var.id,
                "quantity": 2
            }),
        )
        .to_request(),
    )
    .await;
    assert_eq!(bob_res.status(), StatusCode::CREATED);
    let bob_created: V2CreateHoneyBottlesResponse = test::read_body_json(bob_res).await;
    assert!(!bob_created.replayed);
    assert_ne!(bob_created.commit_seq, first.commit_seq);
    assert_eq!(bob_created.bottles.len(), 2);
}

/// Snapshot が欠損した破損ボトルへの GET /bottles/{id} が 500 DATA_INTEGRITY_ERROR を返し DB 詳細を露出しないこと
#[actix_web::test]
async fn corrupted_bottle_snapshot_returns_500_data_integrity_without_leaking_db_details() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;
    let alice: V2TestClient = login_client!(app, "alice", "pw");

    let prod: V2ProductResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products"),
                    &json!({ "name_jp": "破損テスト蜜" }),
                )
                .to_request(),
        )
        .await,
    )
    .await;
    let var: V2VariantResponse = test::read_body_json(
        test::call_service(
            &app,
            alice
                .post_json(
                    &format!("{V2_API_PREFIX}/products/{}/variants", prod.id),
                    &json!({}),
                )
                .to_request(),
        )
        .await,
    )
    .await;

    // Snapshot 欠損ボトルを直接挿入
    let pid: i64 = prod.id;
    let vid: i64 = var.id;
    let orphan_id: i64 = env
        .state
        .transaction_manager()
        .execute_write(
            "TestSeedOrphanBottleHttp",
            LogContext::empty(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let ts: &str = "2026-12-18T00:00:00.000+09:00";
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

    let res = test::call_service(
        &app,
        alice
            .get(&format!("{V2_API_PREFIX}/bottles/{orphan_id}"))
            .to_request(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let err: V2ErrorResponse = test::read_body_json(res).await;
    assert_eq!(err.error_code, "DATA_INTEGRITY_ERROR");
    assert_eq!(err.message, "Internal server error");
    assert!(!err.message.contains("honey_bottle_product_snapshots"));
}

/// Bottle 系の全状態変更エンドポイントで未認証 401・Origin 欠落/不一致 403 が強制されること
#[actix_web::test]
async fn bottle_mutating_endpoints_enforce_auth_401_and_csrf_origin_403() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "alice@example.com", "pw", None, None)
        .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes(cfg, env.state.clone());
    }))
    .await;

    let anon: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    // 未認証 -> 401
    for req in [
        anon.get(&format!("{V2_API_PREFIX}/bottles")).to_request(),
        anon.post_json(
            &format!("{V2_API_PREFIX}/bottles"),
            &json!({ "request_id": Uuid::new_v4().to_string(), "variant_id": 1, "quantity": 1 }),
        )
        .to_request(),
        anon.patch_json(
            &format!("{V2_API_PREFIX}/bottles/1/management-number"),
            &json!({ "user_management_number": "M-1" }),
        )
        .to_request(),
        anon.post_empty(&format!("{V2_API_PREFIX}/bottles/1/archive"))
            .to_request(),
        anon.post_empty(&format!("{V2_API_PREFIX}/bottles/1/restore"))
            .to_request(),
    ] {
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::UNAUTHORIZED);
    }

    // 認証済みでも Origin 欠落 -> 403
    let alice: V2TestClient = login_client!(app, "alice", "pw");
    let cookie = alice.cookie.clone().expect("cookie");
    for req in [
        test::TestRequest::post()
            .uri(&format!("{V2_API_PREFIX}/bottles"))
            .insert_header((HOST, "localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(cookie.clone())
            .set_payload(r#"{"request_id":"550e8400-e29b-41d4-a716-446655440000","variant_id":1,"quantity":1}"#)
            .to_request(),
        test::TestRequest::patch()
            .uri(&format!("{V2_API_PREFIX}/bottles/1/management-number"))
            .insert_header((HOST, "localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(cookie.clone())
            .set_payload(r#"{"user_management_number":"M-1"}"#)
            .to_request(),
        test::TestRequest::post()
            .uri(&format!("{V2_API_PREFIX}/bottles/1/archive"))
            .insert_header((HOST, "localhost:8080"))
            .cookie(cookie.clone())
            .to_request(),
        test::TestRequest::post()
            .uri(&format!("{V2_API_PREFIX}/bottles/1/restore"))
            .insert_header((HOST, "localhost:8080"))
            .cookie(cookie)
            .to_request(),
    ] {
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::FORBIDDEN);
    }
}
