//! `server` 統合テスト共通ハーネスの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

#![allow(dead_code)]

pub mod test_app;
pub mod test_client;

#[allow(unused_imports)]
pub use test_app::V2TestEnv;
#[allow(unused_imports)]
pub use test_client::V2TestClient;
