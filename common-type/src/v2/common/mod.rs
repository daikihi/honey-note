//! HoneyNote v2 共通エラー・メタ DTO の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う。

pub mod error_response;

pub use error_response::V2ErrorResponse;
