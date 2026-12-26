//! `POST /honey-note/api/v2/bottles`（`CreateHoneyBottles`）リクエスト DTO。
//!
//! 不変条件:
//! - `#[serde(deny_unknown_fields)]` により未定義フィールドを拒否する。
//! - `request_id` は UUID v4 文字列を必須とし、Presentation 層（`RequestAdapter`）で検証する。

use crate::v2::bottle::purchase_info_dto::V2PurchaseInfoRequest;
use serde::{Deserialize, Serialize};

/// 物理ボトル作成リクエスト DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2CreateHoneyBottlesRequest {
    pub request_id: String,
    pub variant_id: i64,
    pub quantity: u32,
    #[serde(default)]
    pub purchase: Option<V2PurchaseInfoRequest>,
}

#[cfg(test)]
mod tests {
    use super::V2CreateHoneyBottlesRequest;

    /// 正常な CreateHoneyBottles JSON をパースでき、トップ・ネスト双方の未知フィールドを拒否すること
    #[test]
    fn parses_create_bottles_request_and_rejects_unknown_fields() {
        let valid: &str = r#"{"request_id":"550e8400-e29b-41d4-a716-446655440000","variant_id":1,"quantity":2}"#;
        let parsed: V2CreateHoneyBottlesRequest =
            serde_json::from_str(valid).expect("valid create bottles");
        assert_eq!(parsed.variant_id, 1);
        assert_eq!(parsed.quantity, 2);
        assert!(parsed.purchase.is_none());

        let unknown_top: &str = r#"{"request_id":"550e8400-e29b-41d4-a716-446655440000","variant_id":1,"quantity":2,"extra":true}"#;
        assert!(serde_json::from_str::<V2CreateHoneyBottlesRequest>(unknown_top).is_err());

        let unknown_nested: &str = r#"{"request_id":"550e8400-e29b-41d4-a716-446655440000","variant_id":1,"quantity":2,"purchase":{"purchased_on":"2026-12-20","bogus":1}}"#;
        assert!(serde_json::from_str::<V2CreateHoneyBottlesRequest>(unknown_nested).is_err());
    }
}
