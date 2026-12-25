//! DAO モジュール（`persistence::dao`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 テーブル = 1 ファイルで配置）。

pub mod beekeeper_dao;
pub mod flower_dao;
pub mod honey_bottle_dao;
pub mod idempotency_dao;
pub mod product_dao;
pub mod sequence_dao;
pub mod snapshot_dao;
pub mod user_dao;
pub mod variant_dao;

pub use beekeeper_dao::{find_beekeeper_summary_by_id, PersistedBeekeeperSummary};
pub use flower_dao::find_flower_owner_by_id;
pub use honey_bottle_dao::{
    find_bottle_row_by_id, insert_honey_bottle, list_bottle_rows_by_owner,
    update_bottle_archive_state, update_bottle_management_number, PersistedHoneyBottleRow,
};
pub use idempotency_dao::{
    find_idempotency_key, insert_idempotency_key, PersistedIdempotencyKey,
};
pub use product_dao::{
    find_product_by_id, insert_product, list_product_flower_ids, list_products_by_owner,
};
pub use sequence_dao::{advance_last_serial, find_last_serial};
pub use snapshot_dao::{
    find_product_snapshot_by_bottle_id, insert_product_snapshot, list_bottle_flower_ids,
};
pub use user_dao::{find_user_by_id, find_user_by_username, PersistedUser};
pub use variant_dao::{find_variant_by_id, insert_variant, list_variants_by_product};
