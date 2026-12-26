use config::{Config, File};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Server {
    pub host_name: String,
    pub port: u16,
    pub database_url: String,
    #[serde(default)]
    pub rate_limit: RateLimit,
    /// HoneyNote v2 API 用の任意設定。未指定時は v1 のみで起動する。
    #[serde(default)]
    pub v2: Option<V2ServerConfig>,
}

/// HoneyNote v2 API 起動設定（`[v2]` セクション）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ServerConfig {
    /// v2 専用 SQLite データベースファイルのパス（`sqlite://` URI ではなくファイルパス）。
    #[serde(deserialize_with = "deserialize_v2_database_path")]
    pub database_path: String,
    /// v2 運用ログ（`application.jsonl`）の出力ファイルパス。
    #[serde(deserialize_with = "deserialize_non_empty_string")]
    pub operation_log_path: String,
    /// v2 耐久リカバリジャーナル（`recovery-NNNNNN.open` / `.jsonl`）の出力ディレクトリパス。
    #[serde(deserialize_with = "deserialize_non_empty_string")]
    pub journal_dir: String,
    /// 追加で許可するオリジン一覧（既定は空。`PublicScheme + Host` の同一オリジンは常に許可）。
    #[serde(default, deserialize_with = "deserialize_allowed_origins")]
    pub allowed_origins: Vec<String>,
}

fn deserialize_non_empty_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: String = String::deserialize(deserializer)?;
    if value.trim().is_empty() {
        return Err(serde::de::Error::custom("空文字列は指定できません"));
    }
    Ok(value)
}

fn deserialize_v2_database_path<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: String = deserialize_non_empty_string(deserializer)?;
    let lower: String = value.trim().to_ascii_lowercase();
    if lower.starts_with("sqlite:") {
        return Err(serde::de::Error::custom(
            "v2.database_path には sqlite:// URI ではなくファイルパスを指定してください",
        ));
    }
    Ok(value)
}

fn deserialize_allowed_origins<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw_list: Vec<String> = Vec::<String>::deserialize(deserializer)?;
    let mut normalized: Vec<String> = Vec::with_capacity(raw_list.len());
    for raw in raw_list {
        let trimmed: &str = raw.trim();
        if !is_valid_http_origin(trimmed) {
            return Err(serde::de::Error::custom(format!(
                "v2.allowed_origins に不正なオリジンが指定されています: '{trimmed}'（http:// または https:// のスキーム＋ホスト[:ポート] のみ指定可能）"
            )));
        }
        normalized.push(trimmed.to_ascii_lowercase());
    }
    Ok(normalized)
}

fn is_valid_http_origin(origin: &str) -> bool {
    if origin.is_empty() || origin == "null" || origin == "*" || origin.ends_with('/') {
        return false;
    }
    let lower: String = origin.to_ascii_lowercase();
    let rest: &str = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    if rest.is_empty()
        || rest.contains('@')
        || rest.contains('/')
        || rest.contains('\\')
        || rest.contains('?')
        || rest.contains('#')
        || rest.chars().any(|c: char| c.is_whitespace())
    {
        return false;
    }

    // IPv6 リテラル（[::1] または [::1]:8080）と通常ホスト（host または host:port）を分けて検証する。
    let (host, maybe_port): (&str, Option<&str>) = if let Some(after_open) = rest.strip_prefix('[')
    {
        let Some((ipv6_host, after_close)) = after_open.split_once(']') else {
            return false;
        };
        if after_close.is_empty() {
            (ipv6_host, None)
        } else if let Some(port_part) = after_close.strip_prefix(':') {
            (ipv6_host, Some(port_part))
        } else {
            return false;
        }
    } else if let Some((host_part, port_part)) = rest.split_once(':') {
        (host_part, Some(port_part))
    } else {
        (rest, None)
    };

    if host.is_empty() {
        return false;
    }
    if let Some(port_str) = maybe_port {
        if port_str.is_empty() || !port_str.bytes().all(|b: u8| b.is_ascii_digit()) {
            return false;
        }
        let Ok(port) = port_str.parse::<u16>() else {
            return false;
        };
        if port == 0 {
            return false;
        }
    }
    true
}

/// 環境別のレート制限。未設定の値は従来の制限を引き継ぐ。
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct RateLimit {
    #[serde(deserialize_with = "deserialize_request_interval_ms")]
    pub request_interval_ms: u32,
    #[serde(deserialize_with = "deserialize_burst_size")]
    pub burst_size: u32,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self {
            request_interval_ms: 2000,
            burst_size: 20,
        }
    }
}

fn deserialize_request_interval_ms<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_positive_u32(deserializer, "rate_limit.request_interval_ms")
}

fn deserialize_burst_size<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_positive_u32(deserializer, "rate_limit.burst_size")
}

/// 設定ライブラリによる文字列・小数から整数への暗黙変換を避ける。
fn deserialize_positive_u32<'de, D>(deserializer: D, field: &'static str) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct PositiveIntegerVisitor(&'static str);

    impl<'de> serde::de::Visitor<'de> for PositiveIntegerVisitor {
        type Value = u32;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(formatter, "{} に指定する1以上4294967295以下の整数", self.0)
        }

        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<u32, E> {
            u32::try_from(value)
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| {
                    E::custom(format!(
                        "{} は1以上4294967295以下の整数を指定してください",
                        self.0
                    ))
                })
        }

        fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<u32, E> {
            let value = u64::try_from(value)
                .map_err(|_| E::custom(format!("{} は1以上の整数を指定してください", self.0)))?;
            self.visit_u64(value)
        }
    }

    deserializer.deserialize_any(PositiveIntegerVisitor(field))
}

pub fn load_config(env: &str) -> Result<Server, config::ConfigError> {
    let path = format!("common/config/server/{}.toml", env);
    load_config_from_path(&path)
}

fn load_config_from_path(path: &str) -> Result<Server, config::ConfigError> {
    Config::builder()
        .add_source(File::with_name(path))
        .build()?
        .try_deserialize::<Server>()
}

#[cfg(test)]
mod tests {
    use super::{load_config_from_path, Server};
    use config::{Config, File, FileFormat};

    fn config_with_rate_limit(section: &str) -> Result<Server, config::ConfigError> {
        let contents = format!(
            "host_name = \"127.0.0.1\"\nport = 8080\ndatabase_url = \"sqlite::memory:\"\n{section}"
        );
        Config::builder()
            .add_source(File::from_str(&contents, FileFormat::Toml))
            .build()?
            .try_deserialize()
    }

    #[test]
    fn loads_environment_configs() {
        let config_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/config/server");
        let local = load_config_from_path(&format!("{config_dir}/local.toml")).unwrap();
        assert_eq!(local.host_name, "127.0.0.1");
        assert_eq!(local.port, 8080);
        assert_eq!(local.database_url, "sqlite://resources/db/honey_note.db");
        assert_eq!(local.rate_limit.request_interval_ms, 100);
        assert_eq!(local.rate_limit.burst_size, 60);
        assert!(local.v2.is_none());

        let prod = load_config_from_path(&format!("{config_dir}/prod.example.toml")).unwrap();
        assert_eq!(prod.host_name, "127.0.0.1");
        assert_eq!(prod.port, 8081);
        assert_eq!(
            prod.database_url,
            "sqlite:///var/lib/honey-note/honey_note.db"
        );
        assert_eq!(prod.rate_limit.request_interval_ms, 2000);
        assert_eq!(prod.rate_limit.burst_size, 20);
        assert!(prod.v2.is_none());
    }

    #[test]
    fn reports_missing_config() {
        let result = load_config_from_path(&format!(
            "{}/config/server/missing.toml",
            env!("CARGO_MANIFEST_DIR")
        ));
        assert!(result.is_err());
    }

    #[test]
    fn defaults_rate_limit_for_existing_configs() {
        let config = config_with_rate_limit("").unwrap();
        assert_eq!(config.rate_limit.request_interval_ms, 2000);
        assert_eq!(config.rate_limit.burst_size, 20);
    }

    #[test]
    fn defaults_each_missing_rate_limit_field() {
        for (section, interval, burst) in [
            ("[rate_limit]", 2000, 20),
            ("[rate_limit]\nrequest_interval_ms = 250", 250, 20),
            ("[rate_limit]\nburst_size = 40", 2000, 40),
        ] {
            let config = config_with_rate_limit(section).unwrap();
            assert_eq!(config.rate_limit.request_interval_ms, interval);
            assert_eq!(config.rate_limit.burst_size, burst);
        }
    }

    #[test]
    fn rejects_invalid_rate_limit_values() {
        for field in ["request_interval_ms", "burst_size"] {
            for value in ["0", "-1", "1.5", "true", "\"100\"", "4294967296"] {
                let error = config_with_rate_limit(&format!("[rate_limit]\n{field} = {value}"))
                    .unwrap_err()
                    .to_string();
                assert!(error.contains(field), "{field} = {value}: {error}");
            }
        }
    }

    /// 任意の [v2] セクションが正しく読み込まれ、空パス・journal_dir 欠落・未知キー・不正オリジンを拒否すること
    #[test]
    fn parses_optional_v2_section_and_rejects_invalid_values() {
        let minimal: Server = config_with_rate_limit(
            "[v2]\ndatabase_path = \"resources/db_v2/honey_note_v2.db\"\noperation_log_path = \"logs/v2/application.jsonl\"\njournal_dir = \"logs/v2/journal\"",
        )
        .expect("valid v2 section");
        let v2: super::V2ServerConfig = minimal.v2.expect("v2 config present");
        assert_eq!(v2.database_path, "resources/db_v2/honey_note_v2.db");
        assert_eq!(v2.operation_log_path, "logs/v2/application.jsonl");
        assert_eq!(v2.journal_dir, "logs/v2/journal");
        assert!(v2.allowed_origins.is_empty());

        let with_origins: Server = config_with_rate_limit(
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"http://127.0.0.1:3000\"]",
        )
        .expect("valid v2 with origins");
        assert_eq!(
            with_origins.v2.expect("v2 present").allowed_origins,
            vec!["http://127.0.0.1:3000".to_string()]
        );

        for invalid in [
            "[v2]\ndatabase_path = \"a.db\"",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"  \"",
            "[v2]\ndatabase_path = \"  \"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"\"\njournal_dir = \"journal\"",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nunknown = 1",
            "[v2]\ndatabase_path = \"sqlite://a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"*\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"null\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"http://127.0.0.1:3000/\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"http://user@127.0.0.1:3000\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"ftp://example.com\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"http://example.com/path\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"https://ui.example:65536\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"https://ui.example:abc\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"https://ui.example:0\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"https://ui.example:\"]",
            "[v2]\ndatabase_path = \"a.db\"\noperation_log_path = \"a.jsonl\"\njournal_dir = \"journal\"\nallowed_origins = [\"https://:443\"]",
        ] {
            assert!(
                config_with_rate_limit(invalid).is_err(),
                "expected rejection for:\n{invalid}"
            );
        }
    }
}
