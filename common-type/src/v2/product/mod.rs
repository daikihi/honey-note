//! Product / Variant DTO モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う。

pub mod create_product_request;
pub mod create_variant_request;
pub mod product_response;
pub mod variant_response;

pub use create_product_request::V2CreateProductRequest;
pub use create_variant_request::V2CreateVariantRequest;
pub use product_response::{V2ProductListResponse, V2ProductResponse};
pub use variant_response::{V2VariantListResponse, V2VariantResponse};
