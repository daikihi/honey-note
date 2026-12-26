//! `POST /honey-note/api/v2/bottles`（`CreateHoneyBottles`）レスポンス DTO。

use serde::{Deserialize, Serialize};

/// 作成された物理ボトル 1 本分のサマリ DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2CreatedBottleItem {
    pub id: i64,
    pub serial_number: u64,
    pub display_management_number: String,
    pub created_at: String,
}

/// `CreateHoneyBottles` レスポンス DTO（新規 `201 Created` / リプレイ `200 OK`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2CreateHoneyBottlesResponse {
    pub request_id: String,
    pub replayed: bool,
    pub commit_seq: u64,
    pub bottles: Vec<V2CreatedBottleItem>,
}
