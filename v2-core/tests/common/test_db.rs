//! 実ファイル SQLite ＋実マイグレーション適用テスト用 DB ハーネス（`TestDb`）。
//!
//! 設計ルール:
//! - テスト内に `CREATE TABLE` を手書きしない。
//! - 必ず `TempDir` 配下に一時ファイル SQLite を生成し、`resources/db_v2/migrations/` の
//!   実マイグレーションを適用する（`:memory:` では有効にならない `WAL` / `synchronous=FULL` を
//!   本番同等に検証するため）。

#![allow(dead_code)]

use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use v2_core::persistence::{connect_and_migrate, V2SqliteConfig};

/// テスト終了時に自動削除される独立したファイルベース SQLite v2 データベース。
pub struct TestDb {
    _temp_dir: TempDir,
    db_path: PathBuf,
    pub pool: SqlitePool,
}

impl TestDb {
    /// 一時ディレクトリ上に新規 SQLite ファイルを作成し、埋め込み済み v2 マイグレーションを適用する。
    pub async fn new() -> Self {
        let temp_dir: TempDir = TempDir::new().expect("create temp dir for test db");
        let db_path: PathBuf = temp_dir.path().join("honey_note_v2_test.db");
        let config: V2SqliteConfig = V2SqliteConfig::new(&db_path);
        let pool: SqlitePool = connect_and_migrate(&config)
            .await
            .expect("connect and apply v2 migrations");

        Self {
            _temp_dir: temp_dir,
            db_path,
            pool,
        }
    }

    /// 一時 SQLite データベースファイルのパスを返す。
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
}
