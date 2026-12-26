//! `POST /honey-note/api/v2/products/{product_id}/variants` リクエスト DTO。
//!
//! 不変条件:
//! - `#[serde(deny_unknown_fields)]` により未定義フィールドを拒否する。

use serde::{Deserialize, Serialize};

/// 商品バリエーション新規作成リクエスト。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2CreateVariantRequest {
    #[serde(default)]
    pub variant_label: Option<String>,
    #[serde(default)]
    pub harvest_year: Option<u16>,
    #[serde(default)]
    pub volume_grams: Option<u32>,
    #[serde(default)]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::V2CreateVariantRequest;

    /// 空オブジェクトによる既定 Variant 作成を許容し、未知フィールドを拒否すること
    #[test]
    fn allows_empty_variant_object_and_rejects_unknown_fields() {
        let empty: V2CreateVariantRequest = serde_json::from_str("{}").expect("default variant");
        assert_eq!(empty, V2CreateVariantRequest::default());
        assert!(serde_json::from_str::<V2CreateVariantRequest>(r#"{"unknown":true}"#).is_err());
    }
}
