//! ボトル 1:1 商品スナップショットレスポンス DTO。

use serde::{Deserialize, Serialize};

/// `honey_bottle_product_snapshots` + `honey_bottle_flowers` のレスポンス DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2BottleProductSnapshotResponse {
    pub name_jp: String,
    pub name_en: Option<String>,
    pub beekeeper_name_jp: Option<String>,
    pub beekeeper_name_en: Option<String>,
    pub honey_type: Option<String>,
    pub origin_country: Option<String>,
    pub origin_region: Option<String>,
    pub origin_city: Option<String>,
    pub flower_ids: Vec<i64>,
    pub variant_label: Option<String>,
    pub harvest_year: Option<u16>,
    pub volume_grams: Option<u32>,
    pub product_note: Option<String>,
    pub variant_note: Option<String>,
    pub updated_at: String,
}
