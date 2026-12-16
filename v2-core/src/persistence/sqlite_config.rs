//! SQLite v2 接続設定・埋め込みマイグレーション適用・PRAGMA 検証。
//!
//! 不変条件（Invariants）:
//! - すべての SQLite 接続で以下を強制する:
//!   - `journal_mode = WAL`
//!   - `synchronous = FULL`（2）
//!   - `foreign_keys = ON`（1）
//!   - `busy_timeout = 5000ms`（`V2SqliteConfig` で変更可能）
//! - 本番・バッチ・テストのすべてが `resources/db_v2/migrations/` の同一マイグレーションを適用する。

use crate::error::{CoreError, DbOperationError};
use crate::persistence::transaction::sqlite_guard::clear_connection_authorizer;
use sqlx::migrate::{MigrateError, Migrator};
use sqlx::pool::PoolConnection;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{Row, Sqlite, SqlitePool};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// SQLite ロック待機タイムアウトの既定値（ミリ秒、設計仕様 §13.4）。
pub const DEFAULT_BUSY_TIMEOUT_MS: u64 = 5_000;

/// v2 SQLite 接続プールの既定最大接続数。
pub const DEFAULT_MAX_CONNECTIONS: u32 = 5;

/// `resources/db_v2/migrations/` から埋め込まれた HoneyNote v2 マイグレーション群。
pub static V2_MIGRATOR: Migrator = sqlx::migrate!("../resources/db_v2/migrations");

/// HoneyNote v2 SQLite データベース接続設定。
#[derive(Debug, Clone)]
pub struct V2SqliteConfig {
    /// SQLite データベースファイルのパス。
    pub db_path: PathBuf,
    /// DB ファイルが存在しない場合に新規作成するかどうか。
    pub create_if_missing: bool,
    /// SQLite ロック競合時の待機タイムアウト（既定: 5,000 ms）。
    pub busy_timeout: Duration,
    /// 接続プールの最大接続数。
    pub max_connections: u32,
}

impl V2SqliteConfig {
    /// 指定パスに対し HoneyNote v2 既定値で `V2SqliteConfig` を生成する。
    pub fn new(db_path: impl AsRef<Path>) -> Self {
        Self {
            db_path: db_path.as_ref().to_path_buf(),
            create_if_missing: true,
            busy_timeout: Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS),
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }

    /// SQLite の `busy_timeout` を上書きする。
    pub fn with_busy_timeout(mut self, timeout: Duration) -> Self {
        self.busy_timeout = timeout;
        self
    }

    /// 接続プールの最大接続数を上書きする。
    pub fn with_max_connections(mut self, max_connections: u32) -> Self {
        self.max_connections = max_connections;
        self
    }
}

/// HoneyNote v2 の耐久性・整合性 PRAGMA を強制する `SqliteConnectOptions` を構築する。
pub fn build_connect_options(config: &V2SqliteConfig) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(&config.db_path)
        .create_if_missing(config.create_if_missing)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Full)
        .foreign_keys(true)
        .busy_timeout(config.busy_timeout)
}

/// マイグレーションを適用せず SQLite 接続プールのみ確立する。
///
/// 接続がプールへ返却される際（`after_release`）に、キャンセルされた `execute_write` により
/// 残留したトランザクション制御 authorizer を確実に解除して次回の接続再利用へ影響を残さない。
pub async fn connect_pool(config: &V2SqliteConfig) -> Result<SqlitePool, CoreError> {
    let options: SqliteConnectOptions = build_connect_options(config);
    let pool: SqlitePool = SqlitePoolOptions::new()
        .max_connections(config.max_connections)
        .after_release(|conn, _meta| {
            Box::pin(async move {
                clear_connection_authorizer(conn).await;
                Ok(true)
            })
        })
        .connect_with(options)
        .await
        .map_err(CoreError::from_sqlx)?;
    Ok(pool)
}

/// 埋め込み済みの HoneyNote v2 マイグレーション群を `pool` に適用する。
///
/// SQL 実行に伴うエラー（`SQLITE_BUSY` や制約違反等）は `CoreError::from_sqlx` へ委譲し、
/// SQLite の元エラーコードおよび BUSY 分類を保持する。
pub async fn apply_v2_migrations(pool: &SqlitePool) -> Result<(), CoreError> {
    V2_MIGRATOR.run(pool).await.map_err(|err: MigrateError| match err {
        MigrateError::Execute(sqlx_err) | MigrateError::ExecuteMigration(sqlx_err, _) => {
            CoreError::from_sqlx(sqlx_err)
        }
        other => CoreError::DbOperation(DbOperationError {
            sqlite_code: None,
            is_busy: false,
            message: format!("failed to apply v2 migrations: {other}"),
        }),
    })
}

/// SQLite データベースへ接続し、埋め込み済み v2 マイグレーションを適用する。
pub async fn connect_and_migrate(config: &V2SqliteConfig) -> Result<SqlitePool, CoreError> {
    let pool: SqlitePool = connect_pool(config).await?;
    apply_v2_migrations(&pool).await?;
    Ok(pool)
}

/// 起動時検証・テスト用の SQLite PRAGMA 観測スナップショット。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlitePragmaSnapshot {
    /// 小文字正規化済みの `journal_mode`（ファイル DB では `"wal"` を期待）。
    pub journal_mode: String,
    /// `synchronous` の数値レベル（`0`=OFF, `1`=NORMAL, `2`=FULL, `3`=EXTRA）。
    pub synchronous: i64,
    /// `PRAGMA foreign_keys` が `1`（ON）であれば `true`。
    pub foreign_keys: bool,
    /// 設定済みの `PRAGMA busy_timeout`（ミリ秒）。
    pub busy_timeout_ms: i64,
}

/// プールから 1 接続を取得し、有効な SQLite PRAGMA 値を読み取る。
pub async fn inspect_pragmas(pool: &SqlitePool) -> Result<SqlitePragmaSnapshot, CoreError> {
    let mut conn: PoolConnection<Sqlite> = pool.acquire().await.map_err(CoreError::from_sqlx)?;

    let journal_mode: String = sqlx::query("PRAGMA journal_mode;")
        .fetch_one(&mut *conn)
        .await
        .map_err(CoreError::from_sqlx)?
        .try_get(0)
        .map_err(CoreError::from_sqlx)?;

    let synchronous: i64 = sqlx::query("PRAGMA synchronous;")
        .fetch_one(&mut *conn)
        .await
        .map_err(CoreError::from_sqlx)?
        .try_get(0)
        .map_err(CoreError::from_sqlx)?;

    let foreign_keys: i64 = sqlx::query("PRAGMA foreign_keys;")
        .fetch_one(&mut *conn)
        .await
        .map_err(CoreError::from_sqlx)?
        .try_get(0)
        .map_err(CoreError::from_sqlx)?;

    let busy_timeout_ms: i64 = sqlx::query("PRAGMA busy_timeout;")
        .fetch_one(&mut *conn)
        .await
        .map_err(CoreError::from_sqlx)?
        .try_get(0)
        .map_err(CoreError::from_sqlx)?;

    Ok(SqlitePragmaSnapshot {
        journal_mode: journal_mode.to_ascii_lowercase(),
        synchronous,
        foreign_keys: foreign_keys == 1,
        busy_timeout_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::{V2SqliteConfig, DEFAULT_BUSY_TIMEOUT_MS, DEFAULT_MAX_CONNECTIONS};
    use std::time::Duration;

    /// 既定の V2SqliteConfig が仕様通りの create_if_missing・5000ms・接続数を持つこと
    #[test]
    fn default_config_uses_v2_spec_values() {
        let cfg: V2SqliteConfig = V2SqliteConfig::new("resources/db_v2/honey_note_v2.db");
        assert!(cfg.create_if_missing);
        assert_eq!(
            cfg.busy_timeout,
            Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS)
        );
        assert_eq!(cfg.max_connections, DEFAULT_MAX_CONNECTIONS);
    }
}
