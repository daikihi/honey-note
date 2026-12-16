//! トランザクション内の行単位 DB 変更記録（`DbChange` / `DbChangeOp`）。
//!
//! 責務:
//! - 監査トリガーが `tx_change_buffer` に蓄積した行変更を、順序付き（`change_index`）かつ
//!   型安全な `DbChange` へ厳格変換する。
//! - `INSERT` は `before = None` / `after = Some(Object)`、`DELETE` は `before = Some(Object)` /
//!   `after = None`、`UPDATE` は双方 `Some(Object)` であることを検証し、DB 読込時だけでなく
//!   Journal からの JSON デシリアライズ時にも同じ不変条件を強制する。

use crate::error::DataIntegrityError;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::fmt;

/// SQLite 監査トリガーが捕捉した DML 操作種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DbChangeOp {
    Insert,
    Update,
    Delete,
}

impl DbChangeOp {
    /// DB カラム文字列（`INSERT` / `UPDATE` / `DELETE`）から厳格に復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        match raw {
            "INSERT" => Ok(Self::Insert),
            "UPDATE" => Ok(Self::Update),
            "DELETE" => Ok(Self::Delete),
            other => Err(DataIntegrityError::new(
                source_location,
                field,
                format!("unexpected tx_change_buffer op '{other}'"),
            )),
        }
    }

    /// 永続化・ログ出力用の大文字表現を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
        }
    }
}

impl fmt::Display for DbChangeOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 同一 `WriteTransaction` 内で発生した 1 行分の DB 変更記録（設計仕様 §7.6）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DbChange {
    /// 同一トランザクション内の 0 始まり変更順序（`tx_change_buffer.seq ASC` 順）。
    pub change_index: u32,
    /// 変更対象テーブル名。
    pub table_name: String,
    /// 変更種別（`INSERT` / `UPDATE` / `DELETE`）。
    pub op: DbChangeOp,
    /// 主キー列の JSON オブジェクト（単一 PK・複合 PK 共通）。
    pub record_key: Value,
    /// 変更前の全カラム JSON オブジェクト（`INSERT` 時は `None`）。
    pub before: Option<Value>,
    /// 変更後の全カラム JSON オブジェクト（`DELETE` 時は `None`）。
    pub after: Option<Value>,
}

#[derive(Deserialize)]
struct RawDbChange {
    change_index: u32,
    table_name: String,
    op: DbChangeOp,
    record_key: Value,
    before: Option<Value>,
    after: Option<Value>,
}

impl<'de> Deserialize<'de> for DbChange {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw: RawDbChange = RawDbChange::deserialize(deserializer)?;
        Self::from_validated_values(
            raw.change_index,
            raw.table_name,
            raw.op,
            raw.record_key,
            raw.before,
            raw.after,
            &format!("DbChange[{}]", raw.change_index),
        )
        .map_err(serde::de::Error::custom)
    }
}

impl DbChange {
    /// `tx_change_buffer` の生カラム値から `DbChange` を厳格に構築する。
    pub fn from_buffer_row(
        change_index: u32,
        table_name: String,
        op_raw: &str,
        record_key_json: &str,
        before_json: Option<&str>,
        after_json: Option<&str>,
    ) -> Result<Self, DataIntegrityError> {
        let source_location: String = format!("tx_change_buffer[{change_index}]");
        let op: DbChangeOp = DbChangeOp::from_db_str(op_raw, &source_location, "op")?;
        let record_key: Value =
            parse_json_value(record_key_json, &source_location, "record_key_json")?;
        let before: Option<Value> = match before_json {
            Some(raw) => Some(parse_json_value(raw, &source_location, "before_json")?),
            None => None,
        };
        let after: Option<Value> = match after_json {
            Some(raw) => Some(parse_json_value(raw, &source_location, "after_json")?),
            None => None,
        };

        Self::from_validated_values(
            change_index,
            table_name,
            op,
            record_key,
            before,
            after,
            &source_location,
        )
    }

    fn from_validated_values(
        change_index: u32,
        table_name: String,
        op: DbChangeOp,
        record_key: Value,
        before: Option<Value>,
        after: Option<Value>,
        source_location: &str,
    ) -> Result<Self, DataIntegrityError> {
        if table_name.trim().is_empty() {
            return Err(DataIntegrityError::new(
                source_location,
                "table_name",
                "table_name must not be empty",
            ));
        }

        match record_key.as_object() {
            Some(map) if !map.is_empty() => {}
            _ => {
                return Err(DataIntegrityError::new(
                    source_location,
                    "record_key",
                    "expected non-empty JSON object for record_key",
                ));
            }
        }
        if let Some(ref b) = before {
            if !b.is_object() {
                return Err(DataIntegrityError::new(
                    source_location,
                    "before",
                    "expected JSON object for before row image",
                ));
            }
        }
        if let Some(ref a) = after {
            if !a.is_object() {
                return Err(DataIntegrityError::new(
                    source_location,
                    "after",
                    "expected JSON object for after row image",
                ));
            }
        }

        // 操作種別ごとの before / after 有無不変条件を検証する。
        match op {
            DbChangeOp::Insert => {
                if before.is_some() || after.is_none() {
                    return Err(DataIntegrityError::new(
                        source_location,
                        "before/after",
                        "INSERT change must have before=None and after=Some(Object)",
                    ));
                }
            }
            DbChangeOp::Update => {
                if before.is_none() || after.is_none() {
                    return Err(DataIntegrityError::new(
                        source_location,
                        "before/after",
                        "UPDATE change must have both before=Some(Object) and after=Some(Object)",
                    ));
                }
            }
            DbChangeOp::Delete => {
                if before.is_none() || after.is_some() {
                    return Err(DataIntegrityError::new(
                        source_location,
                        "before/after",
                        "DELETE change must have before=Some(Object) and after=None",
                    ));
                }
            }
        }

        Ok(Self {
            change_index,
            table_name,
            op,
            record_key,
            before,
            after,
        })
    }
}

fn parse_json_value(
    raw: &str,
    source_location: &str,
    field: &str,
) -> Result<Value, DataIntegrityError> {
    serde_json::from_str(raw).map_err(|err| {
        DataIntegrityError::new(
            source_location,
            field,
            format!("invalid JSON in tx_change_buffer: {err}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{DbChange, DbChangeOp};
    use serde_json::json;

    /// INSERT / UPDATE / DELETE の正当なバッファ行が DbChange へ変換され JSON 往復できること
    #[test]
    fn converts_valid_buffer_rows_and_round_trips_json() {
        let ins: DbChange = DbChange::from_buffer_row(
            0,
            "users".to_string(),
            "INSERT",
            r#"{"id":1}"#,
            None,
            Some(r#"{"id":1,"username":"alice"}"#),
        )
        .expect("valid insert");
        assert_eq!(ins.op, DbChangeOp::Insert);
        assert_eq!(ins.record_key, json!({"id": 1}));
        assert!(ins.before.is_none());
        assert_eq!(ins.after, Some(json!({"id": 1, "username": "alice"})));

        let encoded: String = serde_json::to_string(&ins).expect("serialize");
        let decoded: DbChange = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, ins);

        let upd: DbChange = DbChange::from_buffer_row(
            1,
            "users".to_string(),
            "UPDATE",
            r#"{"id":1}"#,
            Some(r#"{"id":1,"username":"alice"}"#),
            Some(r#"{"id":1,"username":"bob"}"#),
        )
        .expect("valid update");
        assert_eq!(upd.op, DbChangeOp::Update);

        let del: DbChange = DbChange::from_buffer_row(
            2,
            "users".to_string(),
            "DELETE",
            r#"{"id":1}"#,
            Some(r#"{"id":1,"username":"bob"}"#),
            None,
        )
        .expect("valid delete");
        assert_eq!(del.op, DbChangeOp::Delete);
    }

    /// before/after 不整合や非オブジェクト JSON を from_buffer_row と JSON Deserialize 双方で拒否すること
    #[test]
    fn rejects_invalid_op_and_mismatched_before_after_shapes() {
        assert!(DbChange::from_buffer_row(
            0,
            "users".to_string(),
            "UPSERT",
            r#"{"id":1}"#,
            None,
            Some(r#"{"id":1}"#)
        )
        .is_err());

        // INSERT なのに before あり（from_buffer_row / Deserialize 双方で拒否）
        assert!(DbChange::from_buffer_row(
            0,
            "users".to_string(),
            "INSERT",
            r#"{"id":1}"#,
            Some(r#"{"id":1}"#),
            Some(r#"{"id":1}"#)
        )
        .is_err());

        let bad_insert_json: &str = r#"{
            "change_index": 0,
            "table_name": "users",
            "op": "INSERT",
            "record_key": {"id": 1},
            "before": {"id": 1},
            "after": {"id": 1}
        }"#;
        assert!(serde_json::from_str::<DbChange>(bad_insert_json).is_err());

        // DELETE なのに after あり（Deserialize で拒否）
        let bad_delete_json: &str = r#"{
            "change_index": 0,
            "table_name": "users",
            "op": "DELETE",
            "record_key": {"id": 1},
            "before": {"id": 1},
            "after": {"id": 1}
        }"#;
        assert!(serde_json::from_str::<DbChange>(bad_delete_json).is_err());

        // record_key が JSON 配列（from_buffer_row / Deserialize 双方で拒否）
        assert!(DbChange::from_buffer_row(
            0,
            "users".to_string(),
            "INSERT",
            r#"[1]"#,
            None,
            Some(r#"{"id":1}"#)
        )
        .is_err());

        let bad_key_json: &str = r#"{
            "change_index": 0,
            "table_name": "users",
            "op": "INSERT",
            "record_key": [1],
            "before": null,
            "after": {"id": 1}
        }"#;
        assert!(serde_json::from_str::<DbChange>(bad_key_json).is_err());

        // record_key が空オブジェクト {}（from_buffer_row / Deserialize 双方で拒否、#11）
        assert!(DbChange::from_buffer_row(
            0,
            "users".to_string(),
            "INSERT",
            r#"{}"#,
            None,
            Some(r#"{"id":1}"#)
        )
        .is_err());

        let empty_key_json: &str = r#"{
            "change_index": 0,
            "table_name": "users",
            "op": "INSERT",
            "record_key": {},
            "before": null,
            "after": {"id": 1}
        }"#;
        assert!(serde_json::from_str::<DbChange>(empty_key_json).is_err());
    }
}
