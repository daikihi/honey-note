//! HoneyNote v2 ユースケース層（`use_case`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（`server` と `batchs` 双方から共通利用される）。

pub mod archive_bottle;
pub mod bottle_queries;
pub mod create_honey_bottles;
pub mod create_product;
pub mod create_variant;
pub mod logging_helper;
pub mod product_queries;
pub mod restore_bottle;
pub mod update_bottle_management_number;

pub use archive_bottle::{
    execute_archive_bottle, BottleStateTransitionOutput, ARCHIVE_BOTTLE_OPERATION,
};
pub use bottle_queries::{get_owned_bottle, list_owned_bottles};
pub use create_honey_bottles::{
    execute_create_honey_bottles, CreateHoneyBottlesOutput, CreatedHoneyBottleItem,
    CREATE_HONEY_BOTTLES_OPERATION,
};
pub use create_product::{
    execute_create_product, CreateProductOutput, CREATE_PRODUCT_OPERATION,
};
pub use create_variant::{
    execute_create_variant, CreateVariantOutput, CREATE_VARIANT_OPERATION,
};
pub use product_queries::{
    get_owned_product, list_owned_products, list_owned_variants_for_product,
};
pub use restore_bottle::{execute_restore_bottle, RESTORE_BOTTLE_OPERATION};
pub use update_bottle_management_number::{
    execute_update_bottle_management_number, UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION,
};
