//! リポジトリモジュール（`persistence::repository`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 集約/リソース = 1 ファイルで配置）。

pub mod honey_bottle_repo;
pub mod idempotency_repo;
pub mod product_repo;
pub mod sequence_repo;
pub mod user_repo;
pub mod variant_repo;

pub use honey_bottle_repo::HoneyBottleRepository;
pub use idempotency_repo::IdempotencyRepository;
pub use product_repo::ProductRepository;
pub use sequence_repo::SequenceRepository;
pub use user_repo::UserRepository;
pub use variant_repo::VariantRepository;
