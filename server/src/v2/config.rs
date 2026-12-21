//! HoneyNote v2 セキュリティ・HTTP 入口設定（`V2SecurityConfig`）。
//!
//! 責務:
//! - 公開スキーム（`http` / `https`）、追加許可オリジン、HTTP ボディ上限（16 KiB）を保持する。
//! - 同一オリジン判定（`PublicScheme + Host`）と追加許可オリジンの照合を 1 箇所に集約する。

use actix_web::http::header::{HeaderMap, HOST};
use actix_web::http::Uri;
use std::collections::HashSet;

/// HoneyNote v2 HTTP リクエストボディの上限バイト数（Phase 0 §4.2 確定値: 16 KiB）。
pub const DEFAULT_V2_MAX_BODY_BYTES: usize = 16 * 1024;

/// v2 API のセキュリティ設定。
#[derive(Debug, Clone)]
pub struct V2SecurityConfig {
    /// 公開側スキーム（`"http"` または `"https"`）。`X-Forwarded-Proto` 等の転送ヘッダは信頼しない。
    public_scheme: String,
    /// `PublicScheme + Host` に加えて許可する明示オリジン一覧（例: `"http://127.0.0.1:3000"`）。
    allowed_origins: HashSet<String>,
    /// JSON リクエストボディの最大許容バイト数（既定: 16,384 バイト）。
    max_body_bytes: usize,
}

impl V2SecurityConfig {
    /// 既定のボディ上限（16 KiB）で `V2SecurityConfig` を生成する。
    ///
    /// 不正な形式のオリジン（`http`/`https` 以外・`"*"`・`"null"`・`userinfo@`・末尾 `/`・
    /// パス／クエリ付き）は無視する（設定ファイル読込側 `V2ServerConfig` でも事前に拒否する）。
    pub fn new(public_scheme: impl Into<String>, allowed_origins: Vec<String>) -> Self {
        let normalized_scheme: String = public_scheme.into().to_ascii_lowercase();
        let origins: HashSet<String> = allowed_origins
            .into_iter()
            .filter_map(|origin: String| parse_canonical_origin(origin.trim()))
            .collect();
        Self {
            public_scheme: normalized_scheme,
            allowed_origins: origins,
            max_body_bytes: DEFAULT_V2_MAX_BODY_BYTES,
        }
    }

    /// 公開側スキームを返す。
    pub fn public_scheme(&self) -> &str {
        &self.public_scheme
    }

    /// HTTP ボディ最大許容バイト数を返す。
    pub const fn max_body_bytes(&self) -> usize {
        self.max_body_bytes
    }

    /// 指定された `Origin` ヘッダ値が同一オリジンまたは明示許可リストに一致するか判定する。
    ///
    /// - `"null"` オリジン、`http`/`https` 以外のスキーム、`userinfo@` 付き、パス／クエリ／末尾 `/` 付きは拒否する。
    /// - `Host` ヘッダが複数存在する場合は曖昧性を避けるため同一オリジン判定を拒否する。
    /// - `X-Forwarded-Proto` / `Forwarded` / `X-Forwarded-Host` は偽装可能なため一切参照しない。
    /// - 運用前提: リバースプロキシ配下では、信頼できないクライアントからの `Host` ヘッダ書き換えを
    ///   プロキシ側で必ず制限すること（v1 `same_origin` と同一前提）。
    pub fn is_origin_allowed(&self, raw_origin: &str, headers: &HeaderMap) -> bool {
        let Some(canonical_origin) = parse_canonical_origin(raw_origin) else {
            return false;
        };

        if let Some(host_header) = single_host_header(headers) {
            let candidate_same_origin: String = format!("{}://{}", self.public_scheme, host_header);
            if let Some(expected_same_origin) = parse_canonical_origin(&candidate_same_origin) {
                if canonical_origin == expected_same_origin {
                    return true;
                }
            }
        }

        self.allowed_origins.contains(&canonical_origin)
    }
}

/// `Origin` 文字列を検証し、標準ポート（`http` の 80、`https` の 443）を省略した
/// 正規化済み `scheme://host[:port]`（小文字）を返す。
fn parse_canonical_origin(raw_origin: &str) -> Option<String> {
    if raw_origin.is_empty()
        || raw_origin == "null"
        || raw_origin == "*"
        || raw_origin.ends_with('/')
    {
        return None;
    }
    let origin_uri: Uri = raw_origin.parse::<Uri>().ok()?;
    let origin_scheme: &str = origin_uri.scheme_str()?;
    let scheme_lower: &str = if origin_scheme.eq_ignore_ascii_case("http") {
        "http"
    } else if origin_scheme.eq_ignore_ascii_case("https") {
        "https"
    } else {
        return None;
    };
    let origin_authority = origin_uri.authority()?;
    let authority_str: &str = origin_authority.as_str();
    if authority_str.is_empty() || authority_str.contains('@') || authority_str.ends_with(':') {
        return None;
    }
    let host: &str = origin_authority.host();
    if host.is_empty() {
        return None;
    }
    if let Some(path_and_query) = origin_uri.path_and_query() {
        let pq: &str = path_and_query.as_str();
        if pq != "/" && !pq.is_empty() {
            return None;
        }
    }

    let host_lower: String = host.to_ascii_lowercase();
    let port: Option<u16> = match origin_authority.port() {
        Some(port_part) => {
            let port_str: &str = port_part.as_str();
            if port_str.is_empty() || !port_str.bytes().all(|b: u8| b.is_ascii_digit()) {
                return None;
            }
            let parsed: u16 = port_str.parse::<u16>().ok()?;
            if parsed == 0 {
                return None;
            }
            Some(parsed)
        }
        None => {
            // port_str() が None のときは authority 全体が host と一致することを確認する。
            if !authority_str.eq_ignore_ascii_case(host) {
                return None;
            }
            None
        }
    };
    let is_default_port: bool =
        matches!((scheme_lower, port), ("http", Some(80)) | ("https", Some(443)));

    match port {
        Some(p) if !is_default_port => Some(format!("{scheme_lower}://{host_lower}:{p}")),
        _ => Some(format!("{scheme_lower}://{host_lower}")),
    }
}

/// `Host` ヘッダがちょうど 1 件のみ存在する場合にその値を返す（複数 `Host` は拒否）。
fn single_host_header(headers: &HeaderMap) -> Option<&str> {
    let mut iter: std::slice::Iter<'_, actix_web::http::header::HeaderValue> =
        headers.get_all(HOST);
    let first: &actix_web::http::header::HeaderValue = iter.next()?;
    if iter.next().is_some() {
        return None;
    }
    first.to_str().ok()
}

#[cfg(test)]
mod tests {
    use super::V2SecurityConfig;
    use actix_web::http::header::{HeaderMap, HeaderName, HeaderValue, HOST};

    fn headers_with_host(host: &str) -> HeaderMap {
        let mut headers: HeaderMap = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_str(host).expect("valid host"));
        headers
    }

    /// 同一オリジンと明示許可オリジンのみ許可し、null・偽装ヘッダ・別スキーム・パス付きを拒否すること
    #[test]
    fn allows_same_origin_and_explicit_origins_only() {
        let cfg: V2SecurityConfig =
            V2SecurityConfig::new("http", vec!["http://127.0.0.1:3000".to_string()]);
        let mut headers: HeaderMap = headers_with_host("localhost:8080");
        headers.insert(
            HeaderName::from_static("x-forwarded-proto"),
            HeaderValue::from_static("https"),
        );

        assert!(cfg.is_origin_allowed("http://localhost:8080", &headers));
        assert!(cfg.is_origin_allowed("http://127.0.0.1:3000", &headers));

        for rejected in [
            "",
            "null",
            "https://localhost:8080",
            "http://localhost:8080/",
            "http://localhost:8080/path",
            "https://evil.example",
            "http://localhost:8081",
            "http://user@localhost:8080",
            "ftp://localhost:8080",
            "*",
        ] {
            assert!(
                !cfg.is_origin_allowed(rejected, &headers),
                "expected rejection for origin {rejected:?}"
            );
        }
    }

    /// 複数の Host ヘッダが存在する場合や allowed_origins の不正値を拒否すること
    #[test]
    fn rejects_multiple_host_headers_and_ignores_invalid_allowed_origins() {
        let cfg: V2SecurityConfig = V2SecurityConfig::new(
            "http",
            vec![
                "*".to_string(),
                "null".to_string(),
                "http://bad.example/".to_string(),
                "http://user@bad.example".to_string(),
                "ftp://bad.example".to_string(),
            ],
        );
        let mut headers: HeaderMap = HeaderMap::new();
        headers.append(HOST, HeaderValue::from_static("localhost:8080"));
        headers.append(HOST, HeaderValue::from_static("evil.example"));

        assert!(!cfg.is_origin_allowed("http://localhost:8080", &headers));
        assert!(!cfg.is_origin_allowed("http://bad.example", &headers));
        assert!(!cfg.is_origin_allowed("null", &headers));
    }

    /// 標準ポート（http:80 / https:443）の明示・省略を正規化して照合し、非標準ポートは区別すること
    #[test]
    fn normalizes_default_ports_and_preserves_non_default_ports() {
        let https_cfg: V2SecurityConfig = V2SecurityConfig::new(
            "https",
            vec![
                "https://ui.example:443".to_string(),
                "http://local-ui.example:80".to_string(),
                "https://custom.example:8443".to_string(),
            ],
        );
        let https_headers_no_port: HeaderMap = headers_with_host("api.example");
        let https_headers_with_443: HeaderMap = headers_with_host("api.example:443");

        // allowed_origins 側で :443 / :80 を明示しても、省略形 Origin と一致すること
        assert!(https_cfg.is_origin_allowed("https://ui.example", &https_headers_no_port));
        assert!(https_cfg.is_origin_allowed("https://ui.example:443", &https_headers_no_port));
        assert!(https_cfg.is_origin_allowed("http://local-ui.example", &https_headers_no_port));
        assert!(https_cfg.is_origin_allowed("http://local-ui.example:80", &https_headers_no_port));

        // 同一オリジン判定でも Host と Origin の :443 省略／明示が一致すること
        assert!(https_cfg.is_origin_allowed("https://api.example", &https_headers_with_443));
        assert!(https_cfg.is_origin_allowed("https://api.example:443", &https_headers_no_port));

        // 非標準ポートやスキーム違いのポートは保持して区別すること
        assert!(https_cfg.is_origin_allowed("https://custom.example:8443", &https_headers_no_port));
        assert!(!https_cfg.is_origin_allowed("https://custom.example", &https_headers_no_port));
        assert!(!https_cfg.is_origin_allowed("https://ui.example:80", &https_headers_no_port));
        assert!(!https_cfg.is_origin_allowed("http://local-ui.example:443", &https_headers_no_port));

        // HTTP 同一オリジンでの :80 省略／明示
        let http_cfg: V2SecurityConfig = V2SecurityConfig::new("http", vec![]);
        let http_headers_with_80: HeaderMap = headers_with_host("localhost:80");
        assert!(http_cfg.is_origin_allowed("http://localhost", &http_headers_with_80));
        assert!(http_cfg.is_origin_allowed("http://localhost:80", &headers_with_host("localhost")));
        assert!(!http_cfg.is_origin_allowed("http://localhost:8080", &headers_with_host("localhost")));

        // IPv6 リテラル＋非標準ポートも保持されること
        let ipv6_cfg: V2SecurityConfig =
            V2SecurityConfig::new("http", vec!["http://[::1]:8080".to_string()]);
        assert!(ipv6_cfg.is_origin_allowed("http://[::1]:8080", &headers_with_host("localhost")));
        assert!(!ipv6_cfg.is_origin_allowed("http://[::1]", &headers_with_host("localhost")));
    }

    /// 範囲外・非数値・0番・空ポートの Origin および allowed_origins をポート省略へ誤変換せず拒否すること
    #[test]
    fn rejects_invalid_and_out_of_range_ports() {
        let cfg: V2SecurityConfig = V2SecurityConfig::new(
            "https",
            vec![
                "https://ui.example:65536".to_string(),
                "https://ui.example:abc".to_string(),
                "https://ui.example:0".to_string(),
                "https://ui.example:+443".to_string(),
                "https://ui.example:".to_string(),
            ],
        );
        let headers: HeaderMap = headers_with_host("api.example");

        // 不正ポート付き allowed_origins が既定ポート https://ui.example として誤登録されないこと
        assert!(!cfg.is_origin_allowed("https://ui.example", &headers));
        assert!(!cfg.is_origin_allowed("https://ui.example:443", &headers));

        // 受信 Origin 側の不正ポートも拒否されること
        for bad in [
            "https://api.example:65536",
            "https://api.example:abc",
            "https://api.example:0",
            "https://api.example:+443",
            "https://api.example:",
        ] {
            assert!(
                !cfg.is_origin_allowed(bad, &headers),
                "expected rejection for invalid port origin {bad:?}"
            );
        }
    }
}
