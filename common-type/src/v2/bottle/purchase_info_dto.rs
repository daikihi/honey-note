//! 購入情報 DTO（リクエスト・レスポンス）。

use serde::{Deserialize, Serialize};

/// ボトル作成・更新時の購入情報リクエスト DTO。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PurchaseInfoRequest {
    /// 購入日（`YYYY-MM-DD` 形式・時刻なし、任意）。
    #[serde(default)]
    pub purchased_on: Option<String>,
    /// 購入場所（任意）。
    #[serde(default)]
    pub purchase_place: Option<String>,
}

/// 購入情報レスポンス DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2PurchaseInfoResponse {
    pub purchased_on: Option<String>,
    pub purchase_place: Option<String>,
}
