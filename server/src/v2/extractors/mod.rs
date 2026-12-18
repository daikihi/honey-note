//! HoneyNote v2 リクエスト抽出子モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う。

pub mod strict_json;

pub use strict_json::StrictJson;
