//! ボトル状態遷移・更新レスポンス DTO（Archive / Restore / ManagementNumber）。

use crate::v2::bottle::bottle_detail_response::V2BottleDetailResponse;
use serde::{Deserialize, Serialize};

/// ボトル状態遷移または属性更新の結果レスポンス DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2BottleStateTransitionResponse {
    /// 実際に状態・値が変更された場合は `true`、無変更冪等時は `false`。
    pub changed: bool,
    /// 変更確定時の論理クロック（無変更冪等時は `null`）。
    pub commit_seq: Option<u64>,
    pub bottle: V2BottleDetailResponse,
}
