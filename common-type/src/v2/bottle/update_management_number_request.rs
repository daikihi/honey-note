//! `PATCH /honey-note/api/v2/bottles/{bottle_id}/management-number` リクエスト DTO。
//!
//! 不変条件:
//! - `#[serde(deny_unknown_fields)]` により未定義フィールドを拒否する。
//! - `user_management_number` キー自体は必須とし、キー省略（`{}`）はデシリアライズエラー（`400 Bad Request`）で拒否する。
//! - 明示的な `{"user_management_number": null}` で解除、文字列で設定を行う。

use serde::{Deserialize, Deserializer, Serialize};

/// 任意管理番号更新リクエスト DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2UpdateManagementNumberRequest {
    /// キー省略（`{}`）による意図しない解除を防ぐため、`deserialize_with` でキー存在を必須とする。
    #[serde(deserialize_with = "deserialize_required_nullable_string")]
    pub user_management_number: Option<String>,
}

fn deserialize_required_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    use super::V2UpdateManagementNumberRequest;

    /// 管理番号の設定・明示 null 解除を受理し、キー省略 {} および未知フィールドを拒否すること
    #[test]
    fn parses_set_and_explicit_null_and_rejects_omitted_or_unknown_fields() {
        let set: V2UpdateManagementNumberRequest =
            serde_json::from_str(r#"{"user_management_number":"M-01"}"#).expect("set");
        assert_eq!(set.user_management_number.as_deref(), Some("M-01"));

        let clear: V2UpdateManagementNumberRequest =
            serde_json::from_str(r#"{"user_management_number":null}"#).expect("clear");
        assert!(clear.user_management_number.is_none());

        assert!(
            serde_json::from_str::<V2UpdateManagementNumberRequest>(r#"{}"#).is_err(),
            "omitted key must be rejected to prevent accidental clearing"
        );

        assert!(serde_json::from_str::<V2UpdateManagementNumberRequest>(
            r#"{"user_management_number":"M-01","extra":1}"#
        )
        .is_err());
    }
}
