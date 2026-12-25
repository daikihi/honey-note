//! Presentation 層 `RequestAdapter` 群の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う。

pub mod bottle_adapter;
pub mod product_adapter;

pub use bottle_adapter::{
    adapt_create_honey_bottles_request, adapt_update_management_number_request, parse_bottle_id,
    to_bottle_detail_response, to_bottle_state_response, to_create_bottles_response,
    MAX_CREATE_BOTTLES_QUANTITY_PER_REQUEST,
};
pub use product_adapter::{
    adapt_create_product_request, adapt_create_variant_request, parse_product_id,
    to_product_response, to_variant_response,
};
