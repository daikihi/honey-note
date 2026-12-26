//! HoneyNote v2 共通 HTTP DTO モジュール（WASM 互換）。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 型 = 1 ファイルで配置）。

pub mod auth;
pub mod bottle;
pub mod common;
pub mod product;
