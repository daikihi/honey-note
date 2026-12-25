//! ボトルアーカイブ（`ArchiveBottleCommand`）用コマンド。

use crate::domain::id::HoneyBottleId;
use serde_json::{json, Value};

/// 指定ボトルを `Archived` 状態へ遷移するコマンド。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveBottleCommand {
    bottle_id: HoneyBottleId,
}

impl ArchiveBottleCommand {
    /// `ArchiveBottleCommand` を構築する。
    pub const fn new(bottle_id: HoneyBottleId) -> Self {
        Self { bottle_id }
    }

    pub const fn bottle_id(&self) -> HoneyBottleId {
        self.bottle_id
    }

    /// 3B 監査ログ（`operation.accepted`）向けの正規化済み JSON 表現を返す。
    pub fn to_normalized_json(&self) -> Value {
        json!({
            "operation": "ArchiveBottle",
            "bottle_id": self.bottle_id.as_i64(),
        })
    }
}
