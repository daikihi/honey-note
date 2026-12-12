//! ドメイン識別子（ID Newtype）モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 ID = 1 ファイルで配置）。

pub mod beekeeper_id;
pub mod bottle_memo_id;
pub mod commit_seq;
pub mod flower_id;
pub mod honey_bottle_id;
pub mod observation_id;
pub mod operation_id;
pub mod prefecture_id;
pub mod product_id;
pub mod request_id;
pub mod transaction_id;
pub mod user_id;
pub mod variant_id;

pub use beekeeper_id::BeekeeperId;
pub use bottle_memo_id::BottleMemoId;
pub use commit_seq::CommitSeq;
pub use flower_id::FlowerId;
pub use honey_bottle_id::HoneyBottleId;
pub use observation_id::ObservationId;
pub use operation_id::OperationId;
pub use prefecture_id::PrefectureId;
pub use product_id::ProductId;
pub use request_id::RequestId;
pub use transaction_id::TransactionId;
pub use user_id::UserId;
pub use variant_id::VariantId;
