//! HoneyNote v2 永続化層（`persistence`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod dao;
pub mod repository;
pub mod sqlite_config;
pub mod transaction;

pub use dao::{PersistedBeekeeperSummary, PersistedHoneyBottleRow, PersistedIdempotencyKey, PersistedUser};
pub use repository::{
    HoneyBottleRepository, IdempotencyRepository, ProductRepository, SequenceRepository,
    UserRepository, VariantRepository,
};

pub use sqlite_config::{
    apply_v2_migrations, build_connect_options, connect_and_migrate, connect_pool,
    inspect_pragmas, SqlitePragmaSnapshot, V2SqliteConfig, DEFAULT_BUSY_TIMEOUT_MS,
    DEFAULT_MAX_CONNECTIONS, V2_MIGRATOR,
};
pub use transaction::{
    DbChange, DbChangeOp, NoopTransactionFaultInjector, TransactionFaultInjector,
    TransactionManager, WriteAction, WriteExecutionResult, WriteTransaction,
};
