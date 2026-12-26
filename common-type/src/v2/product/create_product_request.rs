//! `POST /honey-note/api/v2/products` リクエスト DTO。
//!
//! 不変条件:
//! - `#[serde(deny_unknown_fields)]` により未定義フィールドを拒否する。

use serde::{Deserialize, Serialize};

/// 商品マスター新規作成リクエスト。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2CreateProductRequest {
    pub name_jp: String,
    #[serde(default)]
    pub name_en: Option<String>,
    #[serde(default)]
    pub beekeeper_id: Option<i64>,
    #[serde(default)]
    pub honey_type: Option<String>,
    #[serde(default)]
    pub origin_country: Option<String>,
    #[serde(default)]
    pub origin_region: Option<String>,
    #[serde(default)]
    pub origin_city: Option<String>,
    #[serde(default)]
    pub flower_ids: Vec<i64>,
    #[serde(default)]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::V2CreateProductRequest;

    /// 必須項目のみの正常パース・任意項目既定値および未知フィールド拒否を検証すること
    #[test]
    fn parses_minimal_product_request_and_rejects_unknown_fields() {
        let req: V2CreateProductRequest =
            serde_json::from_str(r#"{"name_jp":"アカシア蜂蜜"}"#).expect("valid minimal");
        assert_eq!(req.name_jp, "アカシア蜂蜜");
        assert!(req.flower_ids.is_empty());
        assert!(req.beekeeper_id.is_none());

        assert!(
            serde_json::from_str::<V2CreateProductRequest>(r#"{"name_jp":"a","extra":1}"#).is_err()
        );
    }
}
