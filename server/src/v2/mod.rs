//! HoneyNote v2 HTTP 入口基盤モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 概念 = 1 ファイルで配置）。

pub mod auth;
pub mod config;
pub mod controllers;
pub mod error;
pub mod extractors;
pub mod middleware;
pub mod request_adapters;
pub mod routes;
pub mod state;

pub use config::{V2SecurityConfig, DEFAULT_V2_MAX_BODY_BYTES};
pub use error::{V2ApiError, V2RejectionRecord};
pub use routes::{configure_v2_routes, configure_v2_routes_with_extra, V2_API_PREFIX};
pub use state::V2AppState;
