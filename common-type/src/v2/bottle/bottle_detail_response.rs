//! ボトル詳細・一覧レスポンス DTO。

use crate::v2::bottle::bottle_snapshot_response::V2BottleProductSnapshotResponse;
use crate::v2::bottle::purchase_info_dto::V2PurchaseInfoResponse;
use serde::{Deserialize, Serialize};

/// 物理ボトル詳細レスポンス DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2BottleDetailResponse {
    pub id: i64,
    pub product_id: i64,
    pub variant_id: i64,
    pub serial_number: u64,
    pub display_management_number: String,
    pub user_management_number: Option<String>,
    pub status: String,
    pub purchase: V2PurchaseInfoResponse,
    pub archived_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub product_snapshot: V2BottleProductSnapshotResponse,
}

/// 物理ボトル一覧レスポンス DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2BottleListResponse {
    pub bottles: Vec<V2BottleDetailResponse>,
}
