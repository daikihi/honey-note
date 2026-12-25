//! `PATCH /honey-note/api/v2/bottles/{bottle_id}/management-number` リクエスト DTO。
//!
//! 不変条件:
//! - `#[serde(deny_unknown_fields)]` により未定義フィールドを拒否する。
//! - `user_management_number: null` で解除、文字列で設定を行う。

use serde::{Deserialize, Serialize};

/// 任意管理番号更新リクエスト DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2UpdateManagementNumberRequest {
    pub user_management_number: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::V2UpdateManagementNumberRequest;

    /// 管理番号の設定・null 解除を受理し、未知フィールドを拒否すること
    #[test]
    fn parses_set_and_clear_and_rejects_unknown_fields() {
        let set: V2UpdateManagementNumberRequest =
            serde_json::from_str(r#"{"user_management_number":"M-01"}"#).expect("set");
        assert_eq!(set.user_management_number.as_deref(), Some("M-01"));

        let clear: V2UpdateManagementNumberRequest =
            serde_json::from_str(r#"{"user_management_number":null}"#).expect("clear");
        assert!(clear.user_management_number.is_none());

        assert!(serde_json::from_str::<V2UpdateManagementNumberRequest>(
            r#"{"user_management_number":"M-01","extra":1}"#
        )
        .is_err());
    }
}
