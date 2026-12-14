//! 共通書き込みトランザクション管理モジュール（`persistence::transaction`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod db_change;
pub mod manager;
pub(crate) mod sqlite_guard;
pub mod write_action;
pub mod write_tx;

pub use db_change::{DbChange, DbChangeOp};
pub use manager::{NoopTransactionFaultInjector, TransactionFaultInjector, TransactionManager};
pub use write_action::{WriteAction, WriteExecutionResult};
pub use write_tx::WriteTransaction;
