//! Variant レスポンス DTO（単体・一覧）。

use serde::{Deserialize, Serialize};

/// 商品バリエーションレスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2VariantResponse {
    pub id: i64,
    pub product_id: i64,
    pub variant_label: Option<String>,
    pub harvest_year: Option<u16>,
    pub volume_grams: Option<u32>,
    pub note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 商品バリエーション一覧レスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2VariantListResponse {
    pub variants: Vec<V2VariantResponse>,
}
