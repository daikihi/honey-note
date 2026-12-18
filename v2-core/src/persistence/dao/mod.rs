//! DAO モジュール（`persistence::dao`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 テーブル = 1 ファイルで配置）。

pub mod user_dao;

pub use user_dao::{find_user_by_id, find_user_by_username, PersistedUser};
