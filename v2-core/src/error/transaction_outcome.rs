//! トランザクション最終結果軸（`TransactionOutcome`）。
//!
//! 責務:
//! - エラー原因（`ErrorCode`）とは独立した軸として、DB トランザクションの最終観測状態を
//!   明示的に表現する（設計仕様 §7.5）。

use serde::{Deserialize, Serialize};
use std::fmt;

/// 書き込みトランザクション試行における最終観測結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionOutcome {
    /// DB トランザクション未開始（バリデーション失敗や事前 Journal 書込失敗など）。
    NotStarted,
    /// 明示的な `ROLLBACK` が成功し、DB 状態に変化がないことが確認済み。
    RolledBack,
    /// SQLite の `COMMIT` 成功が観測済み。
    Committed,
    /// `COMMIT` 直前・直後の障害等により成否を断定できない状態（照合が必要）。
    Unknown,
    /// 先行エラーに伴う明示的 `ROLLBACK` 自体も失敗した状態。
    RollbackFailed,
}

impl TransactionOutcome {
    /// ログおよびエラーレポート用の安定 `snake_case` 文字列を返す。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::RolledBack => "rolled_back",
            Self::Committed => "committed",
            Self::Unknown => "unknown",
            Self::RollbackFailed => "rollback_failed",
        }
    }
}

impl fmt::Display for TransactionOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::TransactionOutcome;

    /// TransactionOutcome の全 5 状態が snake_case で JSON Round-trip すること
    #[test]
    fn serializes_and_deserializes_all_outcomes_in_snake_case() {
        let cases: [(TransactionOutcome, &str); 5] = [
            (TransactionOutcome::NotStarted, "\"not_started\""),
            (TransactionOutcome::RolledBack, "\"rolled_back\""),
            (TransactionOutcome::Committed, "\"committed\""),
            (TransactionOutcome::Unknown, "\"unknown\""),
            (TransactionOutcome::RollbackFailed, "\"rollback_failed\""),
        ];

        for (outcome, expected_json) in cases {
            let actual: String = serde_json::to_string(&outcome).expect("serialize outcome");
            assert_eq!(actual, expected_json);
            let round_trip: TransactionOutcome =
                serde_json::from_str(&actual).expect("deserialize outcome");
            assert_eq!(round_trip, outcome);
        }
    }
}
