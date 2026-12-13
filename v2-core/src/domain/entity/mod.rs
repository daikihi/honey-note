//! ドメインエンティティ（`domain::entity`）モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 Entity = 1 ファイルで配置）。

pub mod honey_bottle;
pub mod honey_bottle_memo;
pub mod honey_observation;
pub mod product;
pub mod product_snapshot;
pub mod variant;

pub use honey_bottle::{BottleStatus, HoneyBottle, PurchaseInfo, StateTransitionOutcome};
pub use honey_bottle_memo::HoneyBottleMemo;
pub use honey_observation::{HoneyObservation, ObservationAttributes};
pub use product::HoneyProduct;
pub use product_snapshot::HoneyBottleProductSnapshot;
pub use variant::HoneyProductVariant;
