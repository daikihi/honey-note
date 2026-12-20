//! T-10：HoneyNote v2 認証・セッション失効・所有権・CORS / Origin / CSRF・DTO・16 KiB 統合テスト。

mod common;

use actix_cors::Cors;
use actix_session::Session;
use actix_web::cookie::{Cookie, SameSite};
use actix_web::http::header::{
    HeaderValue, ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_REQUEST_METHOD, CONTENT_LENGTH, CONTENT_TYPE, HOST, ORIGIN,
};
use actix_web::http::StatusCode;
use actix_web::{test, web, App, FromRequest, HttpRequest, HttpResponse};
use bytes::Bytes;
use common::{V2TestClient, V2TestEnv};
use common_type::models::session::SessionData;
use common_type::v2::auth::{V2AuthUserResponse, V2LogoutResponse};
use common_type::v2::common::V2ErrorResponse;
use serde::Deserialize;
use serde_json::json;
use server::v2::auth::{require_owner, AuthenticatedV2User};
use server::v2::extractors::StrictJson;
use server::v2::middleware::{
    build_v1_session_middleware, HttpRequestContext, V1_SESSION_COOKIE_NAME,
    V2_SESSION_COOKIE_NAME, X_REQUEST_ID_HEADER,
};
use server::v2::{
    configure_v2_routes, configure_v2_routes_with_extra, DEFAULT_V2_MAX_BODY_BYTES, V2_API_PREFIX,
};
use v2_core::domain::id::UserId;
use v2_core::logging::{EventEnvelope, LogEvent};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EchoPayload {
    value: String,
}

async fn echo_handler(payload: StrictJson<EchoPayload>) -> HttpResponse {
    HttpResponse::Ok().json(json!({ "len": payload.value.len() }))
}

async fn owned_resource_handler(
    req: HttpRequest,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, server::v2::V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let owner_id: UserId = UserId::new(path.into_inner()).expect("valid owner id");
    require_owner(user.user_id(), owner_id, &http_request_id)?;
    Ok(HttpResponse::Ok().json(json!({ "owner_id": owner_id.as_i64() })))
}

async fn issue_v1_session_handler(session: Session) -> HttpResponse {
    session
        .insert("user", SessionData::new(1, "alice".to_string()))
        .expect("insert v1 session");
    HttpResponse::Ok().finish()
}

async fn check_v1_session_handler(session: Session) -> HttpResponse {
    match session.get::<SessionData>("user") {
        Ok(Some(data)) => HttpResponse::Ok().json(json!({ "user_id": data.user_id })),
        _ => HttpResponse::Unauthorized().finish(),
    }
}

fn header_str<'a, B>(res: &'a actix_web::dev::ServiceResponse<B>, name: &str) -> Option<&'a str> {
    res.headers()
        .get(name)
        .and_then(|value: &HeaderValue| value.to_str().ok())
}

/// 未認証アクセスが 401 となり X-Request-Id とボディ http_request_id が一致すること
#[actix_web::test]
async fn rejects_unauthenticated_access_to_me() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;

    let client: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    let res = test::call_service(&app, client.get("/honey-note/api/v2/auth/me").to_request()).await;

    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let header_req_id: String = header_str(&res, X_REQUEST_ID_HEADER)
        .expect("X-Request-Id header")
        .to_string();
    let body: V2ErrorResponse = test::read_body_json(res).await;
    assert_eq!(body.error_code, "AUTHENTICATION_ERROR");
    assert_eq!(body.validation_code, "UNAUTHENTICATED");
    assert_eq!(body.http_request_id, header_req_id);
}

/// ログインで HttpOnly・SameSite=Lax Cookie が発行され、/me 取得とログアウトで失効すること
#[actix_web::test]
async fn login_sets_cookie_attributes_and_allows_me_and_logout() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(
        1,
        "alice",
        "alice@example.com",
        "password123",
        Some("アリス"),
        None,
    )
    .await;

    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;

    let mut client: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    let login_res = test::call_service(
        &app,
        client
            .post_json(
                "/honey-note/api/v2/auth/login",
                &json!({ "username": "  ALICE  ", "password": "password123" }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(login_res.status(), StatusCode::OK);
    let issued_cookie: Cookie<'static> = client
        .capture_session_cookie(login_res.response())
        .expect("session cookie issued");
    assert_eq!(issued_cookie.name(), V2_SESSION_COOKIE_NAME);
    assert_eq!(issued_cookie.path(), Some(V2_API_PREFIX));
    assert_eq!(issued_cookie.http_only(), Some(true));
    assert_eq!(issued_cookie.same_site(), Some(SameSite::Lax));
    // ローカルモードでは Set-Cookie に Secure 属性が付かないため None になる。
    assert_eq!(issued_cookie.secure(), None);

    let login_body: V2AuthUserResponse = test::read_body_json(login_res).await;
    assert_eq!(login_body.user_id, 1);
    assert_eq!(login_body.username, "alice");
    assert_eq!(login_body.display_name.as_deref(), Some("アリス"));

    let me_res =
        test::call_service(&app, client.get("/honey-note/api/v2/auth/me").to_request()).await;
    assert_eq!(me_res.status(), StatusCode::OK);
    let me_body: V2AuthUserResponse = test::read_body_json(me_res).await;
    assert_eq!(me_body, login_body);

    let logout_res = test::call_service(
        &app,
        client
            .post_empty("/honey-note/api/v2/auth/logout")
            .to_request(),
    )
    .await;
    assert_eq!(logout_res.status(), StatusCode::OK);
    let cleared_cookie: Option<Cookie<'static>> =
        client.capture_session_cookie(logout_res.response());
    assert!(cleared_cookie.is_some());
    assert!(client.cookie.is_none());
    let logout_body: V2LogoutResponse = test::read_body_json(logout_res).await;
    assert!(logout_body.logged_out);

    let me_after =
        test::call_service(&app, client.get("/honey-note/api/v2/auth/me").to_request()).await;
    assert_eq!(me_after.status(), StatusCode::UNAUTHORIZED);
}

/// 誤パスワード・不在ユーザー・退会済みユーザーのログインが 401 で拒否されること
#[actix_web::test]
async fn rejects_invalid_credentials_and_terminated_user_login() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "a@example.com", "pw-ok", None, None)
        .await;
    env.insert_user(
        2,
        "expired",
        "e@example.com",
        "pw-ok",
        None,
        Some("2026-12-18T00:00:00.000+09:00"),
    )
    .await;

    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;
    let client: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");

    for (username, password, expected_code) in [
        ("alice", "wrong", "INVALID_CREDENTIALS"),
        ("nobody", "pw-ok", "INVALID_CREDENTIALS"),
        ("expired", "wrong", "INVALID_CREDENTIALS"),
        ("expired", "pw-ok", "USER_EXPIRED"),
    ] {
        let res = test::call_service(
            &app,
            client
                .post_json(
                    "/honey-note/api/v2/auth/login",
                    &json!({ "username": username, "password": password }),
                )
                .to_request(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let body: V2ErrorResponse = test::read_body_json(res).await;
        assert_eq!(body.error_code, "AUTHENTICATION_ERROR");
        assert_eq!(body.validation_code, expected_code);
    }
}

/// 退会済み・削除済みユーザーのリクエストが 401 となり session.purge() で Cookie が掃除されること
#[actix_web::test]
async fn purges_session_cookie_for_terminated_and_deleted_users() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "a@example.com", "pw", None, None)
        .await;
    env.insert_user(2, "bob", "b@example.com", "pw", None, None)
        .await;

    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;

    // 1. 退会済み（terminated_at 設定）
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
    assert!(alice.cookie.is_some());

    sqlx::query("UPDATE users SET terminated_at = '2026-12-18T00:10:00.000+09:00' WHERE id = 1")
        .execute(&env.pool)
        .await
        .expect("terminate alice");

    let me_res =
        test::call_service(&app, alice.get("/honey-note/api/v2/auth/me").to_request()).await;
    assert_eq!(me_res.status(), StatusCode::UNAUTHORIZED);
    let purged: Cookie<'static> = alice
        .capture_session_cookie(me_res.response())
        .expect("purged Set-Cookie must be returned");
    assert!(
        purged.value().is_empty()
            || purged
                .max_age()
                .map(|d| d.is_zero() || d.is_negative())
                .unwrap_or(false)
    );
    let body: V2ErrorResponse = test::read_body_json(me_res).await;
    assert_eq!(body.validation_code, "USER_EXPIRED");

    // 2. ユーザー行削除済み
    let mut bob: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    let bob_login = test::call_service(
        &app,
        bob.post_json(
            "/honey-note/api/v2/auth/login",
            &json!({ "username": "bob", "password": "pw" }),
        )
        .to_request(),
    )
    .await;
    bob.capture_session_cookie(bob_login.response());
    sqlx::query("DELETE FROM users WHERE id = 2")
        .execute(&env.pool)
        .await
        .expect("delete bob");

    let bob_me = test::call_service(&app, bob.get("/honey-note/api/v2/auth/me").to_request()).await;
    assert_eq!(bob_me.status(), StatusCode::UNAUTHORIZED);
    let bob_purged: Option<Cookie<'static>> = bob.capture_session_cookie(bob_me.response());
    assert!(bob_purged.is_some());
    assert!(bob.cookie.is_none());
}

/// users テーブルの破損日時を自動修復せず 500 DATA_INTEGRITY_ERROR で拒否すること
#[actix_web::test]
async fn rejects_corrupted_user_row_with_500_without_repair() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "a@example.com", "pw", None, None)
        .await;

    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;

    let mut client: V2TestClient = V2TestClient::new("localhost:8080", "http://localhost:8080");
    let login_res = test::call_service(
        &app,
        client
            .post_json(
                "/honey-note/api/v2/auth/login",
                &json!({ "username": "alice", "password": "pw" }),
            )
            .to_request(),
    )
    .await;
    client.capture_session_cookie(login_res.response());

    sqlx::query("UPDATE users SET terminated_at = '2026-12-18T00:00:00Z' WHERE id = 1")
        .execute(&env.pool)
        .await
        .expect("corrupt terminated_at");

    let res = test::call_service(&app, client.get("/honey-note/api/v2/auth/me").to_request()).await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body: V2ErrorResponse = test::read_body_json(res).await;
    assert_eq!(body.error_code, "DATA_INTEGRITY_ERROR");
}

/// 他ユーザー所有リソースへのアクセスが 403 AUTHORIZATION_ERROR / FORBIDDEN_RESOURCE で拒否されること
#[actix_web::test]
async fn rejects_other_users_resource_with_403() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "a@example.com", "pw", None, None)
        .await;
    env.insert_user(2, "bob", "b@example.com", "pw", None, None)
        .await;

    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes_with_extra(cfg, env.state.clone(), |extra| {
            extra.route("/_test/items/{owner_id}", web::get().to(owned_resource_handler));
        });
    }))
    .await;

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

    let own_res = test::call_service(
        &app,
        alice.get("/honey-note/api/v2/_test/items/1").to_request(),
    )
    .await;
    assert_eq!(own_res.status(), StatusCode::OK);

    let other_res = test::call_service(
        &app,
        alice.get("/honey-note/api/v2/_test/items/2").to_request(),
    )
    .await;
    assert_eq!(other_res.status(), StatusCode::FORBIDDEN);
    let body: V2ErrorResponse = test::read_body_json(other_res).await;
    assert_eq!(body.error_code, "AUTHORIZATION_ERROR");
    assert_eq!(body.validation_code, "FORBIDDEN_RESOURCE");
}

/// 状態変更メソッドで Origin 欠落・不正・null・偽装ヘッダを 403 で拒否し、許可オリジンのみ通すこと
#[actix_web::test]
async fn enforces_origin_csrf_on_state_changing_methods() {
    let env: V2TestEnv = V2TestEnv::new_in_memory(
        "http",
        vec![
            "http://127.0.0.1:3000".to_string(),
            "https://ui.example:443".to_string(),
        ],
    )
    .await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes_with_extra(cfg, env.state.clone(), |extra| {
            extra
                .route("/_test/echo", web::post().to(echo_handler))
                .route("/_test/echo", web::put().to(echo_handler))
                .route("/_test/echo", web::patch().to(echo_handler))
                .route("/_test/echo", web::delete().to(echo_handler));
        });
    }))
    .await;

    // Origin 欠落
    let missing = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"value":"ok"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(missing.status(), StatusCode::FORBIDDEN);
    let missing_body: V2ErrorResponse = test::read_body_json(missing).await;
    assert_eq!(missing_body.validation_code, "ORIGIN_MISSING");

    // 不正 Origin（null・別ドメイン・X-Forwarded-Proto 偽装・パス付き）
    for bad_origin in [
        "https://evil.example",
        "null",
        "https://localhost:8080",
        "http://localhost:8080/path",
    ] {
        let res = test::call_service(
            &app,
            test::TestRequest::put()
                .uri("/honey-note/api/v2/_test/echo")
                .insert_header((HOST, "localhost:8080"))
                .insert_header(("X-Forwarded-Proto", "https"))
                .insert_header((ORIGIN, bad_origin))
                .insert_header((CONTENT_TYPE, "application/json"))
                .set_payload(r#"{"value":"ok"}"#)
                .to_request(),
        )
        .await;
        assert_eq!(
            res.status(),
            StatusCode::FORBIDDEN,
            "expected 403 for {bad_origin}"
        );
        let body: V2ErrorResponse = test::read_body_json(res).await;
        assert_eq!(body.validation_code, "ORIGIN_MISMATCH");
    }

    // DELETE メソッド: Origin 欠落 → 403、同一オリジン → 200
    let delete_missing = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"value":"ok"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(delete_missing.status(), StatusCode::FORBIDDEN);

    let delete_ok = test::call_service(
        &app,
        test::TestRequest::delete()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"value":"ok"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(delete_ok.status(), StatusCode::OK);

    // 非 UTF-8 の Origin ヘッダ → 403 ORIGIN_INVALID
    let invalid_origin = HeaderValue::from_bytes(b"http://localhost/\xff").expect("raw bytes");
    let non_utf8 = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, invalid_origin))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"value":"ok"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(non_utf8.status(), StatusCode::FORBIDDEN);
    let non_utf8_body: V2ErrorResponse = test::read_body_json(non_utf8).await;
    assert_eq!(non_utf8_body.validation_code, "ORIGIN_INVALID");

    // 同一オリジン・明示許可オリジン・標準ポート正規化（:443 省略形）は通過する
    for ok_origin in [
        "http://localhost:8080",
        "http://127.0.0.1:3000",
        "https://ui.example",
    ] {
        let res = test::call_service(
            &app,
            test::TestRequest::patch()
                .uri("/honey-note/api/v2/_test/echo")
                .insert_header((HOST, "localhost:8080"))
                .insert_header((ORIGIN, ok_origin))
                .insert_header((CONTENT_TYPE, "application/json"))
                .set_payload(r#"{"value":"ok"}"#)
                .to_request(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK, "expected 200 for {ok_origin}");
    }
}

/// v1 側 Cors::permissive() を維持しつつ、v2 には許可外オリジンの ACAO ヘッダが漏れないこと
#[actix_web::test]
async fn does_not_leak_permissive_cors_to_v2_while_keeping_v1_permissive() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    let app = test::init_service(
        App::new()
            .configure(|cfg| configure_v2_routes(cfg, env.state.clone()))
            .service(
                web::scope("")
                    .wrap(build_v1_session_middleware(env.session_key.clone(), false))
                    .wrap(Cors::permissive())
                    .route(
                        "/api/v1-dummy",
                        web::get().to(|| async { HttpResponse::Ok().finish() }),
                    ),
            ),
    )
    .await;

    let v1_res = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/api/v1-dummy")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "https://evil.example"))
            .to_request(),
    )
    .await;
    assert_eq!(v1_res.status(), StatusCode::OK);
    assert!(v1_res.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).is_some());

    let v2_get = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/honey-note/api/v2/auth/me")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "https://evil.example"))
            .to_request(),
    )
    .await;
    assert!(v2_get.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    let v2_post = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "https://evil.example"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"username":"a","password":"b"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(v2_post.status(), StatusCode::FORBIDDEN);
    assert!(v2_post.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    // OPTIONS preflight: 許可外オリジンは ACAO なし・X-Request-Id 付与・ログ記録、
    // 許可オリジンは ACAO + ACAC あり・X-Request-Id 付与・request.received 記録
    let preflight_bad = test::call_service(
        &app,
        test::TestRequest::default()
            .method(actix_web::http::Method::OPTIONS)
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "https://evil.example"))
            .insert_header((ACCESS_CONTROL_REQUEST_METHOD, "POST"))
            .to_request(),
    )
    .await;
    assert!(preflight_bad
        .headers()
        .get(ACCESS_CONTROL_ALLOW_ORIGIN)
        .is_none());
    let preflight_bad_req_id: String = header_str(&preflight_bad, X_REQUEST_ID_HEADER)
        .expect("preflight rejected must include X-Request-Id")
        .to_string();
    let preflight_bad_status: StatusCode = preflight_bad.status();

    let preflight_ok = test::call_service(
        &app,
        test::TestRequest::default()
            .method(actix_web::http::Method::OPTIONS)
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((ACCESS_CONTROL_REQUEST_METHOD, "POST"))
            .to_request(),
    )
    .await;
    assert_eq!(
        preflight_ok
            .headers()
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:8080")
    );
    assert_eq!(
        preflight_ok
            .headers()
            .get(ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    let preflight_ok_req_id: String = header_str(&preflight_ok, X_REQUEST_ID_HEADER)
        .expect("preflight ok must include X-Request-Id")
        .to_string();

    let snapshot: Vec<EventEnvelope> = env
        .memory_logger
        .as_ref()
        .expect("in-memory logger")
        .snapshot();
    let ok_events: Vec<&EventEnvelope> = snapshot
        .iter()
        .filter(|ev: &&EventEnvelope| {
            ev.context.http_request_id.as_deref() == Some(preflight_ok_req_id.as_str())
        })
        .collect();
    assert_eq!(ok_events.len(), 1);
    assert!(matches!(ok_events[0].body, LogEvent::RequestReceived(_)));

    let bad_events: Vec<&EventEnvelope> = snapshot
        .iter()
        .filter(|ev: &&EventEnvelope| {
            ev.context.http_request_id.as_deref() == Some(preflight_bad_req_id.as_str())
        })
        .collect();
    assert!(
        preflight_bad_status.is_client_error(),
        "rejected preflight must return 4xx, got {preflight_bad_status}"
    );
    assert_eq!(bad_events.len(), 2);
    assert!(matches!(bad_events[0].body, LogEvent::RequestReceived(_)));
    assert!(matches!(bad_events[1].body, LogEvent::RequestRejected(_)));

    // 許可オリジンからの GET にも ACAO が返る
    let v2_get_ok = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/honey-note/api/v2/auth/me")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .to_request(),
    )
    .await;
    assert_eq!(
        v2_get_ok
            .headers()
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:8080")
    );
}

/// deny_unknown_fields・JSON 構文不正・Content-Type 不正が適切に拒否されること
#[actix_web::test]
async fn enforces_deny_unknown_fields_and_content_type() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes_with_extra(cfg, env.state.clone(), |extra| {
            extra.route("/_test/echo", web::post().to(echo_handler));
        });
    }))
    .await;

    let unknown = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"value":"ok","extra":123}"#)
            .to_request(),
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    let unknown_body: V2ErrorResponse = test::read_body_json(unknown).await;
    assert_eq!(unknown_body.error_code, "DTO_VALIDATION_ERROR");
    assert_eq!(unknown_body.validation_code, "UNKNOWN_FIELD");

    let syntax = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(r#"{"value": "#)
            .to_request(),
    )
    .await;
    assert_eq!(syntax.status(), StatusCode::BAD_REQUEST);
    let syntax_body: V2ErrorResponse = test::read_body_json(syntax).await;
    assert_eq!(syntax_body.validation_code, "INVALID_JSON");

    let bad_ct = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "text/plain"))
            .set_payload(r#"{"value":"ok"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(bad_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let bad_ct_body: V2ErrorResponse = test::read_body_json(bad_ct).await;
    assert_eq!(bad_ct_body.validation_code, "UNSUPPORTED_MEDIA_TYPE");
}

/// 16 KiB（16,384 バイト）ちょうどを受理し、16,385 バイトを 413 Payload Too Large で拒否すること
#[actix_web::test]
async fn enforces_exact_16kib_body_size_limit() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    let app = test::init_service(App::new().configure(|cfg| {
        configure_v2_routes_with_extra(cfg, env.state.clone(), |extra| {
            extra.route("/_test/echo", web::post().to(echo_handler));
        });
    }))
    .await;

    let prefix: &str = r#"{"value":""#;
    let suffix: &str = r#""}"#;
    let overhead: usize = prefix.len() + suffix.len();
    let exact_payload: String = format!(
        "{prefix}{}{suffix}",
        "a".repeat(DEFAULT_V2_MAX_BODY_BYTES - overhead)
    );
    assert_eq!(exact_payload.len(), DEFAULT_V2_MAX_BODY_BYTES);

    let ok_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(exact_payload)
            .to_request(),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::OK);

    let over_payload: String = format!(
        "{prefix}{}{suffix}",
        "a".repeat(DEFAULT_V2_MAX_BODY_BYTES - overhead + 1)
    );
    assert_eq!(over_payload.len(), DEFAULT_V2_MAX_BODY_BYTES + 1);

    let over_res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/_test/echo")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(over_payload)
            .to_request(),
    )
    .await;
    assert_eq!(over_res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body: V2ErrorResponse = test::read_body_json(over_res).await;
    assert_eq!(body.error_code, "DTO_VALIDATION_ERROR");
    assert_eq!(body.validation_code, "PAYLOAD_TOO_LARGE");
}

/// v1 セッション Cookie（honey_note_session）では v2 認証を通過できず、
/// v2 の退会拒否・失効・ログアウトでも v1 セッション Cookie が破棄されないこと
#[actix_web::test]
async fn v1_and_v2_session_cookies_are_strictly_isolated() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    env.insert_user(1, "alice", "a@example.com", "pw", None, None)
        .await;
    env.insert_user(
        2,
        "expired",
        "e@example.com",
        "pw",
        None,
        Some("2026-12-18T00:00:00.000+09:00"),
    )
    .await;

    let app = test::init_service(
        App::new()
            .configure(|cfg| configure_v2_routes(cfg, env.state.clone()))
            .service(
                web::scope("")
                    .wrap(build_v1_session_middleware(env.session_key.clone(), false))
                    .route("/_test/v1-login", web::post().to(issue_v1_session_handler))
                    .route("/_test/v1-me", web::get().to(check_v1_session_handler)),
            ),
    )
    .await;

    // 1. v1 ログイン Cookie（honey_note_session）を取得
    let v1_login = test::call_service(
        &app,
        test::TestRequest::post().uri("/_test/v1-login").to_request(),
    )
    .await;
    let v1_cookie: Cookie<'static> = v1_login
        .response()
        .cookies()
        .find(|c: &Cookie<'_>| c.name() == V1_SESSION_COOKIE_NAME)
        .expect("v1 session cookie issued")
        .into_owned();

    // v1 Cookie だけでは v2 認証を通過できない
    let v2_with_v1_only = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/honey-note/api/v2/auth/me")
            .insert_header((HOST, "localhost:8080"))
            .cookie(v1_cookie.clone())
            .to_request(),
    )
    .await;
    assert_eq!(v2_with_v1_only.status(), StatusCode::UNAUTHORIZED);

    // 2. v1 Cookie を持ったまま v2 の退会済みログインを拒否されても v1 Cookie は触られない
    let expired_login = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(v1_cookie.clone())
            .set_payload(r#"{"username":"expired","password":"pw"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(expired_login.status(), StatusCode::UNAUTHORIZED);
    assert!(
        expired_login
            .response()
            .cookies()
            .all(|c: Cookie<'_>| c.name() != V1_SESSION_COOKIE_NAME),
        "v2 rejection must never touch v1 session cookie"
    );

    // 3. v2 で通常ログイン → v2 退会後の /me 拒否でも v2 Cookie のみ破棄され v1 Cookie は無傷
    let v2_login = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/login")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .insert_header((CONTENT_TYPE, "application/json"))
            .cookie(v1_cookie.clone())
            .set_payload(r#"{"username":"alice","password":"pw"}"#)
            .to_request(),
    )
    .await;
    assert_eq!(v2_login.status(), StatusCode::OK);
    let v2_cookie: Cookie<'static> = v2_login
        .response()
        .cookies()
        .find(|c: &Cookie<'_>| c.name() == V2_SESSION_COOKIE_NAME)
        .expect("v2 session cookie issued")
        .into_owned();

    sqlx::query("UPDATE users SET terminated_at = '2026-12-18T00:20:00.000+09:00' WHERE id = 1")
        .execute(&env.pool)
        .await
        .expect("terminate alice");

    let v2_me_expired = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/honey-note/api/v2/auth/me")
            .insert_header((HOST, "localhost:8080"))
            .cookie(v1_cookie.clone())
            .cookie(v2_cookie.clone())
            .to_request(),
    )
    .await;
    assert_eq!(v2_me_expired.status(), StatusCode::UNAUTHORIZED);
    assert!(v2_me_expired
        .response()
        .cookies()
        .any(|c: Cookie<'_>| c.name() == V2_SESSION_COOKIE_NAME));
    assert!(v2_me_expired
        .response()
        .cookies()
        .all(|c: Cookie<'_>| c.name() != V1_SESSION_COOKIE_NAME));

    // 4. v2 ログアウトでも v1 Cookie には一切触れず、v1 /_test/v1-me は引き続き 200 OK
    let v2_logout = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/logout")
            .insert_header((HOST, "localhost:8080"))
            .insert_header((ORIGIN, "http://localhost:8080"))
            .cookie(v1_cookie.clone())
            .cookie(v2_cookie)
            .to_request(),
    )
    .await;
    assert_eq!(v2_logout.status(), StatusCode::OK);
    assert!(v2_logout
        .response()
        .cookies()
        .all(|c: Cookie<'_>| c.name() != V1_SESSION_COOKIE_NAME));

    let v1_still_logged_in = test::call_service(
        &app,
        test::TestRequest::get()
            .uri("/_test/v1-me")
            .cookie(v1_cookie)
            .to_request(),
    )
    .await;
    assert_eq!(v1_still_logged_in.status(), StatusCode::OK);
}

/// 本番モード（is_production = true）では Set-Cookie に Secure 属性が付与されること
#[actix_web::test]
async fn sets_secure_cookie_flag_in_production_mode() {
    let env: V2TestEnv = V2TestEnv::new_in_memory_with_cookie_secure("https", vec![], true).await;
    env.insert_user(1, "alice", "a@example.com", "pw", None, None)
        .await;

    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;

    let mut client: V2TestClient = V2TestClient::new("example.com", "https://example.com");
    let login_res = test::call_service(
        &app,
        client
            .post_json(
                "/honey-note/api/v2/auth/login",
                &json!({ "username": "alice", "password": "pw" }),
            )
            .to_request(),
    )
    .await;
    assert_eq!(login_res.status(), StatusCode::OK);
    let issued_cookie: Cookie<'static> = client
        .capture_session_cookie(login_res.response())
        .expect("session cookie issued");
    assert_eq!(issued_cookie.name(), V2_SESSION_COOKIE_NAME);
    assert_eq!(issued_cookie.path(), Some(V2_API_PREFIX));
    assert_eq!(issued_cookie.http_only(), Some(true));
    assert_eq!(issued_cookie.same_site(), Some(SameSite::Lax));
    assert_eq!(issued_cookie.secure(), Some(true));
}

/// POST /logout が Origin なしで 403 となること
#[actix_web::test]
async fn rejects_logout_without_origin() {
    let env: V2TestEnv = V2TestEnv::new_in_memory("http", vec![]).await;
    let app = test::init_service(
        App::new().configure(|cfg| configure_v2_routes(cfg, env.state.clone())),
    )
    .await;

    let res = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/honey-note/api/v2/auth/logout")
            .insert_header((HOST, "localhost:8080"))
            .to_request(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let body: V2ErrorResponse = test::read_body_json(res).await;
    assert_eq!(body.validation_code, "ORIGIN_MISSING");
}

/// Content-Length なしのストリーミング超過・過小偽装・不正 Content-Length を拒否すること
#[actix_web::test]
async fn enforces_16kib_streaming_limit_and_rejects_invalid_content_length() {
    let prefix: &str = r#"{"value":""#;
    let suffix: &str = r#""}"#;
    let overhead: usize = prefix.len() + suffix.len();
    let exact: String = format!(
        "{prefix}{}{suffix}",
        "a".repeat(DEFAULT_V2_MAX_BODY_BYTES - overhead)
    );
    let over: String = format!(
        "{prefix}{}{suffix}",
        "a".repeat(DEFAULT_V2_MAX_BODY_BYTES - overhead + 1)
    );

    // 1. Content-Length なし・ちょうど 16 KiB → 受理
    let req_ok: HttpRequest = test::TestRequest::post()
        .insert_header((CONTENT_TYPE, "application/json"))
        .to_http_request();
    let mut pl_ok: actix_web::dev::Payload = actix_web::dev::Payload::from(Bytes::from(exact));
    assert!(StrictJson::<EchoPayload>::from_request(&req_ok, &mut pl_ok)
        .await
        .is_ok());

    // 2. Content-Length なし・16 KiB + 1 → 413 PAYLOAD_TOO_LARGE
    let req_over: HttpRequest = test::TestRequest::post()
        .insert_header((CONTENT_TYPE, "application/json"))
        .to_http_request();
    let mut pl_over: actix_web::dev::Payload =
        actix_web::dev::Payload::from(Bytes::from(over.clone()));
    let err_over: actix_web::Error =
        StrictJson::<EchoPayload>::from_request(&req_over, &mut pl_over)
            .await
            .expect_err("must reject streaming overflow");
    assert_eq!(
        err_over.as_response_error().status_code(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // 3. Content-Length を小さく偽装しても実バイト超過で 413
    let req_spoof: HttpRequest = test::TestRequest::post()
        .insert_header((CONTENT_TYPE, "application/json"))
        .insert_header((CONTENT_LENGTH, "10"))
        .to_http_request();
    let mut pl_spoof: actix_web::dev::Payload = actix_web::dev::Payload::from(Bytes::from(over));
    let err_spoof: actix_web::Error =
        StrictJson::<EchoPayload>::from_request(&req_spoof, &mut pl_spoof)
            .await
            .expect_err("must reject spoofed content-length");
    assert_eq!(
        err_spoof.as_response_error().status_code(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // 4. 不正 Content-Length ("abc") → 400
    let req_bad_len: HttpRequest = test::TestRequest::post()
        .insert_header((CONTENT_TYPE, "application/json"))
        .insert_header((CONTENT_LENGTH, "abc"))
        .to_http_request();
    let mut pl_bad_len: actix_web::dev::Payload =
        actix_web::dev::Payload::from(Bytes::from_static(br#"{"value":"ok"}"#));
    let err_bad_len: actix_web::Error =
        StrictJson::<EchoPayload>::from_request(&req_bad_len, &mut pl_bad_len)
            .await
            .expect_err("must reject invalid content-length");
    assert_eq!(
        err_bad_len.as_response_error().status_code(),
        StatusCode::BAD_REQUEST
    );
}
