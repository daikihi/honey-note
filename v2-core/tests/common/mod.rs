//! `v2-core` 統合テスト共通ハーネスの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

#![allow(dead_code)]

pub mod fake_clock;
pub mod fault_journal;
pub mod test_db;

#[allow(unused_imports)]
pub use test_db::TestDb;
