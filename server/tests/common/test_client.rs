//! 本物のログイン Cookie・`Host`・`Origin` ヘッダを扱う HTTP テストクライアント（`V2TestClient`）。

#![allow(dead_code)]

use actix_web::cookie::Cookie;
use actix_web::http::header::{CONTENT_TYPE, HOST, ORIGIN};
use actix_web::test::TestRequest;
use serde::Serialize;
use server::v2::middleware::V2_SESSION_COOKIE_NAME;

/// セッション Cookie と既定 `Host` / `Origin` を保持するテスト用リクエストビルダ。
#[derive(Debug, Clone)]
pub struct V2TestClient {
    pub host: String,
    pub origin: String,
    pub cookie: Option<Cookie<'static>>,
}

impl V2TestClient {
    /// 指定 `host` / `origin`（例: `"localhost:8080"`, `"http://localhost:8080"`）で生成する。
    pub fn new(host: &str, origin: &str) -> Self {
        Self {
            host: host.to_string(),
            origin: origin.to_string(),
            cookie: None,
        }
    }

    /// レスポンスに含まれる `honey_note_v2_session` の `Set-Cookie` をクライアントへ反映する。
    pub fn capture_session_cookie<B>(
        &mut self,
        response: &actix_web::HttpResponse<B>,
    ) -> Option<Cookie<'static>> {
        let found: Option<Cookie<'static>> = response
            .cookies()
            .find(|c: &Cookie<'_>| c.name() == V2_SESSION_COOKIE_NAME)
            .map(|c: Cookie<'_>| c.into_owned());
        if let Some(ref cookie) = found {
            if cookie.value().is_empty()
                || cookie
                    .max_age()
                    .map(|d| d.is_zero() || d.is_negative())
                    .unwrap_or(false)
            {
                self.cookie = None;
            } else {
                self.cookie = Some(cookie.clone());
            }
        }
        found
    }

    /// `Host` および保持中 Cookie を付与した `GET` リクエストを構築する。
    pub fn get(&self, uri: &str) -> TestRequest {
        let mut req: TestRequest = TestRequest::get()
            .uri(uri)
            .insert_header((HOST, self.host.clone()));
        if let Some(ref cookie) = self.cookie {
            req = req.cookie(cookie.clone());
        }
        req
    }

    /// `Host`・`Origin`・`Content-Type: application/json`・Cookie を付与した `POST` リクエストを構築する。
    pub fn post_json<T: Serialize>(&self, uri: &str, body: &T) -> TestRequest {
        let bytes: Vec<u8> = serde_json::to_vec(body).expect("serialize test json");
        let mut req: TestRequest = TestRequest::post()
            .uri(uri)
            .insert_header((HOST, self.host.clone()))
            .insert_header((ORIGIN, self.origin.clone()))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(bytes);
        if let Some(ref cookie) = self.cookie {
            req = req.cookie(cookie.clone());
        }
        req
    }

    /// `Host`・`Origin`・`Content-Type: application/json`・Cookie を付与した `PATCH` リクエストを構築する。
    pub fn patch_json<T: Serialize>(&self, uri: &str, body: &T) -> TestRequest {
        let bytes: Vec<u8> = serde_json::to_vec(body).expect("serialize test json");
        let mut req: TestRequest = TestRequest::patch()
            .uri(uri)
            .insert_header((HOST, self.host.clone()))
            .insert_header((ORIGIN, self.origin.clone()))
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(bytes);
        if let Some(ref cookie) = self.cookie {
            req = req.cookie(cookie.clone());
        }
        req
    }

    /// `Host`・`Origin`・Cookie を付与したボディなし `POST` リクエストを構築する。
    pub fn post_empty(&self, uri: &str) -> TestRequest {
        let mut req: TestRequest = TestRequest::post()
            .uri(uri)
            .insert_header((HOST, self.host.clone()))
            .insert_header((ORIGIN, self.origin.clone()));
        if let Some(ref cookie) = self.cookie {
            req = req.cookie(cookie.clone());
        }
        req
    }
}
