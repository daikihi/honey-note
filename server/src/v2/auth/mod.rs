//! HoneyNote v2 認証・認可モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う。

pub mod authenticated_user;
pub mod ownership;
pub mod session_data;

pub use authenticated_user::AuthenticatedV2User;
pub use ownership::require_owner;
pub use session_data::{V2SessionData, V2_SESSION_KEY, V2_SESSION_VERSION};
