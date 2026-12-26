//! ボトル任意管理番号更新（`UpdateBottleManagementNumberCommand`）用コマンド。

use crate::domain::id::HoneyBottleId;
use crate::domain::values::UserManagementNumber;
use serde_json::{json, Value};

/// 指定ボトルの `user_management_number` を設定または解除（`None`）するコマンド。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateBottleManagementNumberCommand {
    bottle_id: HoneyBottleId,
    user_management_number: Option<UserManagementNumber>,
}

impl UpdateBottleManagementNumberCommand {
    /// `UpdateBottleManagementNumberCommand` を構築する。
    pub fn new(
        bottle_id: HoneyBottleId,
        user_management_number: Option<UserManagementNumber>,
    ) -> Self {
        Self {
            bottle_id,
            user_management_number,
        }
    }

    pub const fn bottle_id(&self) -> HoneyBottleId {
        self.bottle_id
    }

    pub fn user_management_number(&self) -> Option<&UserManagementNumber> {
        self.user_management_number.as_ref()
    }

    /// 3B 監査ログ（`operation.accepted`）向けの正規化済み JSON 表現を返す。
    pub fn to_normalized_json(&self) -> Value {
        json!({
            "operation": "UpdateBottleManagementNumber",
            "bottle_id": self.bottle_id.as_i64(),
            "user_management_number": self.user_management_number.as_ref().map(UserManagementNumber::as_str),
        })
    }
}
