//! `CreateHoneyBottles` ユースケースの入出力型。

use crate::clock::JstDateTime;
use crate::domain::id::{CommitSeq, HoneyBottleId, RequestId};
use crate::domain::values::SerialNumber;
use serde::{Deserialize, Serialize};

/// `CreateHoneyBottles` で作成された物理ボトル 1 本分の結果サマリ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedHoneyBottleItem {
    pub id: HoneyBottleId,
    pub serial_number: SerialNumber,
    pub display_management_number: String,
    pub created_at: JstDateTime,
}

/// `CreateHoneyBottles` ユースケースの実行結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateHoneyBottlesOutput {
    pub request_id: RequestId,
    pub replayed: bool,
    pub commit_seq: CommitSeq,
    pub bottles: Vec<CreatedHoneyBottleItem>,
}
