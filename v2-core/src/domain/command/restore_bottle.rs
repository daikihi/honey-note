//! ボトル復元（`RestoreBottleCommand`）用コマンド。

use crate::domain::id::HoneyBottleId;
use serde_json::{json, Value};

/// 指定ボトルを `Active` 状態へ復元するコマンド。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreBottleCommand {
    bottle_id: HoneyBottleId,
}

impl RestoreBottleCommand {
    /// `RestoreBottleCommand` を構築する。
    pub const fn new(bottle_id: HoneyBottleId) -> Self {
        Self { bottle_id }
    }

    pub const fn bottle_id(&self) -> HoneyBottleId {
        self.bottle_id
    }

    /// 3B 監査ログ（`operation.accepted`）向けの正規化済み JSON 表現を返す。
    pub fn to_normalized_json(&self) -> Value {
        json!({
            "operation": "RestoreBottle",
            "bottle_id": self.bottle_id.as_i64(),
        })
    }
}
