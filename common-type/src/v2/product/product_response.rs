//! Product レスポンス DTO（単体・一覧）。

use serde::{Deserialize, Serialize};

/// 商品マスターレスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2ProductResponse {
    pub id: i64,
    pub name_jp: String,
    pub name_en: Option<String>,
    pub beekeeper_id: Option<i64>,
    pub honey_type: Option<String>,
    pub origin_country: Option<String>,
    pub origin_region: Option<String>,
    pub origin_city: Option<String>,
    pub flower_ids: Vec<i64>,
    pub note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 商品マスター一覧レスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2ProductListResponse {
    pub products: Vec<V2ProductResponse>,
}
