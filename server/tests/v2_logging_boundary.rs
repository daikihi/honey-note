//! T-11：HoneyNote v2 HTTP ログ境界（`request.received` / `request.rejected`）および機密非出力統合テスト。

mod common;

use actix_web::cookie::Cookie;
use actix_web::http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use actix_web::http::StatusCode;
use actix_web::{test, web, App, HttpRequest, HttpResponse};
use common::{V2TestClient, V2TestEnv};
use serde::Deserialize;
use serde_json::json;
use server::v2::auth::{require_owner, AuthenticatedV2User};
use server::v2::extractors::StrictJson;
use server::v2::middleware::{build_session_middleware, HttpRequestContext, X_REQUEST_ID_HEADER};
use server::v2::{configure_v2_routes, configure_v2_routes_with_extra, DEFAULT_V2_MAX_BODY_BYTES};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use v2_core::domain::id::UserId;
use v2_core::logging::{EventEnvelope, InMemoryOperationLogger, LogEvent};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SampleDto {
    count: u32,
}

async fn sample_handler(payload: StrictJson<SampleDto>) -> HttpResponse {
    HttpResponse::Ok().json(json!({ "count": payload.count }))
}

async fn owned_handler(
    req: HttpRequest,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, server::v2::V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let owner_id: UserId = UserId::new(path.into_inner()).expect("valid owner id");
    require_owner(user.user_id(), owner_id, &http_request_id)?;
    Ok(HttpResponse::Ok().finish())
}

fn events_for_request<'a>(events: &'a [EventEnvelope], req_id: &str) -> Vec<&'a EventEnvelope> {
    events
        .iter()
        .filter(|ev: &&EventEnvelope| ev.context.http_request_id.as_deref() == Some(req_id))
        .collect()
}

/// DTO 構文不正・未知フィールド・16 KiB 超過・未認証・Origin 不正・所有権違反のすべてで
/// 同一 http_request_id の request.received → request.rejected が重複なく記録されること
#[actix_web::test]
async fn records_request_received_and_rejected_on_all_failure_paths() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "a@example.com", "pw", None, None)
        .await;
    env.insert_user(2, "bob", "b@example.com", "pw", None, None)
        .await;

    let app = test::init_service(
        App::new()
            .wrap(build_session_middleware(env.session_key.clone(), false))
            .configure(|cfg| {
                configure_v2_routes_with_extra(cfg, env.state.clone(), |extra| {
                    extra
                        .route("/_test/sample", web::post().to(sample_handler))
                        .route("/_test/items/{owner_id}", web::get().to(owned_handler));
                });
            }),
    )
    .await;

    let logger: &Arc<InMemoryOperationLogger> = env.memory_logger.as_ref().expect("in-memory logger");

    // 1. 正常リクエスト: request.received のみ
    let ok_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/sample")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"count":1}"#)
            .to_request(),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::OK);
    let ok_id: String = ok_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 2. JSON 構文不正
    let syntax_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/sample")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"count":"#)
            .to_request(),
    )
    .await;
    assert_eq!(syntax_res.status(), StatusCode::BAD_REQUEST);
    let syntax_id: String = syntax_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 3. 未知フィールド
    let unknown_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/sample")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"count":1,"extra":2}"#)
            .to_request(),
    )
    .await;
    assert_eq!(unknown_res.status(), StatusCode::BAD_REQUEST);
    let unknown_id: String = unknown_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 4. 16 KiB 超過
    let over_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/sample")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(" ".repeat(DEFAULT_V2_MAX_BODY_BYTES + 1))
            .to_request(),
    )
    .await;
    assert_eq!(over_res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let over_id: String = over_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 5. 未認証
    let unauth_res = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/honey-note/api/v2/auth/me")
            .insert_header((HOST, "localhost:8080"))
            .to_request(),
    )
    .await;
    assert_eq!(unauth_res.status(), StatusCode::UNAUTHORIZED);
    let unauth_id: String = unauth_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 6. Origin 不正
    let csrf_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/sample")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "https://evil.example"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"count":1}"#)
            .to_request(),
    )
    .await;
    assert_eq!(csrf_res.status(), StatusCode::FORBIDDEN);
    let csrf_id: String = csrf_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 7. 所有権違反（actor_user_id も記録される）
    let mut alice: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    let login_res = test::call_service(
        &app,
        alice
            .post_json(
                "/honey-note/api/v2/auth/login",
                &json!({ "username": "alice", "password": "pw" }),
            )
            .to_request(),
    )
    .await;
    alice.capture_session_cookie(login_res.response());
    let owner_res = test::call_service(
        &app,
        alice.get("/honey-note/api/v2/_test/items/2").to_request(),
    )
    .await;
    assert_eq!(owner_res.status(), StatusCode::FORBIDDEN);
    let owner_id: String = owner_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 8. 退会済み（USER_EXPIRED）
    sqlx::query("UPDATE users SET terminated_at = '2026-12-18T00:05:00.000+09:00' WHERE id = 1")
        .execute(&env.pool)
        .await
        .expect("terminate alice");
    let expired_res =
        test::call_service(&app, alice.get("/honey-note/api/v2/auth/me").to_request()).await;
    assert_eq!(expired_res.status(), StatusCode::UNAUTHORIZED);
    let expired_id: String = expired_res
        .headers()
        .get(X_REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let snapshot: Vec<EventEnvelope> = logger.snapshot();

    let ok_events: Vec<&EventEnvelope> = events_for_request(&snapshot, &ok_id);
    assert_eq!(ok_events.len(), 1);
    assert!(matches!(ok_events[0].body, LogEvent::RequestReceived(_)));

    for (req_id, expected_code) in [
        (&syntax_id, "INVALID_JSON"),
        (&unknown_id, "UNKNOWN_FIELD"),
        (&over_id, "PAYLOAD_TOO_LARGE"),
        (&unauth_id, "UNAUTHENTICATED"),
        (&csrf_id, "ORIGIN_MISMATCH"),
        (&owner_id, "FORBIDDEN_RESOURCE"),
        (&expired_id, "USER_EXPIRED"),
    ] {
        let evs: Vec<&EventEnvelope> = events_for_request(&snapshot, req_id);
        assert_eq!(evs.len(), 2, "expected 2 events for {expected_code}");
        assert!(matches!(evs[0].body, LogEvent::RequestReceived(_)));
        match &evs[1].body {
            LogEvent::RequestRejected(payload) => {
                assert_eq!(payload.validation_code, expected_code);
            }
            other => panic!("expected RequestRejected, got {other:?}"),
        }
    }

    let owner_events: Vec<&EventEnvelope> = events_for_request(&snapshot, &owner_id);
    assert_eq!(
        owner_events[1].context.actor_user_id,
        Some(UserId::new(1).expect("id 1"))
    );
}

/// 実ファイル application.jsonl に Cookie・Authorization・Password・Email・クエリ・不正 JSON 内秘密値が
/// 一切含まれないこと
#[actix_web::test]
async fn never_leaks_secrets_into_operation_log_file() {
    let secret_password: &str = "SUPER_SECRET_PASSWORD_98765";
    let secret_email: &str = "secret-alice-98765@example.com";
    let secret_bearer: &str = "BEARER_TOKEN_XYZ_98765";
    let secret_query: &str = "QUERY_SECRET_98765";
    let secret_unknown_field: &str = "UNKNOWN_KEY_SECRET_98765";
    let secret_bad_type_val: &str = "TYPE_ERR_SECRET_98765";
    let secret_cookie_val: &str = "COOKIE_SECRET_VALUE_98765";

    let env: V2TestEnv = V2TestEnv::new_with_file_logger("http", vec![]).await;
    env.insert_user(1, "alice", secret_email, secret_password, None, None)
        .await;

    let app = test::init_service(
        App::new()
            .wrap(build_session_middleware(env.session_key.clone(), false))
            .configure(|cfg| {
                configure_v2_routes(cfg, env.state.clone());
            }),
    )
    .await;

    let mut client: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");

    // 1. 正常ログイン（クエリ・Authorization・ダミー Cookie 同梱）
    let login_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!(
                "/honey-note/api/v2/auth/login?token={secret_query}"
            ))
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((AUTHORIZATION, format!("Bearer {secret_bearer}")))
            .cookie(Cookie::new("extra_cookie", secret_cookie_val))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(
                serde_json::to_vec(&json!({
                    "username": "alice",
                    "password": secret_password
                }))
                .unwrap(),
            )
            .to_request(),
    )
    .await;
    assert_eq!(login_res.status(), StatusCode::OK);
    let real_session_cookie: Cookie<'static> = client
        .capture_session_cookie(login_res.response())
        .expect("issued session cookie");
    let real_session_val: String = real_session_cookie.value().to_string();

    // 2. 認証済み /me（クエリ付き）
    let _ = test::call_service(
        &app,
        client
            .get(&format!("/honey-note/api/v2/auth/me?secret={secret_query}"))
            .insert_header((AUTHORIZATION, format!("Bearer {secret_bearer}")))
            .to_request(),
    )
    .await;

    // 3. 未知フィールドエラー（キー名・値に秘密値を含む）— レスポンス本文にも漏れないことを検証
    let unknown_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(format!(
                r#"{{"username":"alice","password":"{secret_password}","{secret_unknown_field}":"{secret_email}"}}"#
            ))
            .to_request(),
    )
    .await;
    let unknown_body: String = String::from_utf8(test::read_body(unknown_res).await.to_vec())
        .expect("utf8 error response");
    for s in [secret_password, secret_unknown_field, secret_email] {
        assert!(!unknown_body.contains(s), "secret leaked into response: {s}");
    }

    // 4. 型不一致エラー（不正 JSON 値に秘密値を含む）— レスポンス本文にも漏れないことを検証
    let bad_type_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(format!(
                r#"{{"username":["{secret_bad_type_val}"],"password":"{secret_password}"}}"#
            ))
            .to_request(),
    )
    .await;
    let bad_type_body: String = String::from_utf8(test::read_body(bad_type_res).await.to_vec())
        .expect("utf8 error response");
    for s in [secret_bad_type_val, secret_password] {
        assert!(!bad_type_body.contains(s), "secret leaked into response: {s}");
    }

    // 5. 誤パスワード失敗
    let _ = test::call_service(
        &app,
        client
            .post_json(
                "/honey-note/api/v2/auth/login",
                &json!({ "username": "alice", "password": format!("WRONG_{secret_password}") }),
            )
            .to_request(),
    )
    .await;

    let log_path: &PathBuf = env.log_file_path.as_ref().expect("log file path");
    let raw_log: String = fs::read_to_string(log_path).expect("read application.jsonl");
    assert!(!raw_log.is_empty(), "log file should contain events");

    for forbidden in [
        secret_password,
        secret_email,
        secret_bearer,
        secret_query,
        secret_unknown_field,
        secret_bad_type_val,
        secret_cookie_val,
        real_session_val.as_str(),
    ] {
        assert!(
            !raw_log.contains(forbidden),
            "secret leaked into application.jsonl: {forbidden}"
        );
    }
}
