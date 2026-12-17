//! 全イベント共通の追跡コンテキスト（`LogContext`）。
//!
//! 責務:
//! - HTTP 試行 ID・冪等性 RequestId・業務 OperationId・DB TransactionId・論理クロック CommitSeq・
//!   実行ユーザー UserId を構造化して保持する。
//! - 認証トークン・Cookie・パスワード・メールアドレスなどの機密フィールドを型レベルで含めない。

use crate::domain::id::{CommitSeq, OperationId, RequestId, TransactionId, UserId};
use serde::{Deserialize, Serialize};

/// 全構造化ログイベントおよび RecoveryJournal イベントで共有される追跡コンテキスト（設計仕様 §7.2）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogContext {
    /// HTTP 試行ごとに発行される識別子（再送のたびに異なる）。
    pub http_request_id: Option<String>,
    /// クライアント発行の冪等性キー（再送時も維持される）。
    pub request_id: Option<RequestId>,
    /// 業務操作（UseCase 実行）単位の識別子。
    pub operation_id: Option<OperationId>,
    /// DB 書き込みトランザクション試行の識別子。
    pub transaction_id: Option<TransactionId>,
    /// DB 書き込み確定順序を表す論理クロック。
    pub commit_seq: Option<CommitSeq>,
    /// 操作を実行した認証済みユーザーの ID（未認証時は `None`）。
    pub actor_user_id: Option<UserId>,
}

impl LogContext {
    /// すべての追跡 ID が未設定の空コンテキストを生成する。
    pub fn empty() -> Self {
        Self::default()
    }

    /// `http_request_id` を設定した新しいコンテキストを返す。
    pub fn with_http_request_id(mut self, http_request_id: impl Into<String>) -> Self {
        self.http_request_id = Some(http_request_id.into());
        self
    }

    /// `request_id` を設定した新しいコンテキストを返す。
    pub fn with_request_id(mut self, request_id: RequestId) -> Self {
        self.request_id = Some(request_id);
        self
    }

    /// `operation_id` を設定した新しいコンテキストを返す。
    pub fn with_operation_id(mut self, operation_id: OperationId) -> Self {
        self.operation_id = Some(operation_id);
        self
    }

    /// `transaction_id` を設定した新しいコンテキストを返す。
    pub fn with_transaction_id(mut self, transaction_id: TransactionId) -> Self {
        self.transaction_id = Some(transaction_id);
        self
    }

    /// `commit_seq` を設定した新しいコンテキストを返す。
    pub fn with_commit_seq(mut self, commit_seq: CommitSeq) -> Self {
        self.commit_seq = Some(commit_seq);
        self
    }

    /// 以前の試行の `commit_seq` を消去（`None` 化）した新しいコンテキストを返す。
    pub fn without_commit_seq(mut self) -> Self {
        self.commit_seq = None;
        self
    }

    /// `actor_user_id` を設定した新しいコンテキストを返す。
    pub fn with_actor_user_id(mut self, actor_user_id: UserId) -> Self {
        self.actor_user_id = Some(actor_user_id);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::LogContext;
    use crate::domain::id::{CommitSeq, OperationId, RequestId, TransactionId, UserId};

    /// LogContext の全フィールド設定および JSON Round-trip が完全一致すること
    #[test]
    fn round_trips_full_and_empty_log_context() {
        let empty: LogContext = LogContext::empty();
        let empty_json: String = serde_json::to_string(&empty).expect("serialize empty");
        let empty_decoded: LogContext =
            serde_json::from_str(&empty_json).expect("deserialize empty");
        assert_eq!(empty_decoded, empty);

        let full: LogContext = LogContext::empty()
            .with_http_request_id("http-001")
            .with_request_id(RequestId::new_v4())
            .with_operation_id(OperationId::new_v4())
            .with_transaction_id(TransactionId::new_v4())
            .with_commit_seq(CommitSeq::new(42).unwrap())
            .with_actor_user_id(UserId::new(7).unwrap());

        let full_json: String = serde_json::to_string(&full).expect("serialize full");
        let full_decoded: LogContext = serde_json::from_str(&full_json).expect("deserialize full");
        assert_eq!(full_decoded, full);
    }
}
