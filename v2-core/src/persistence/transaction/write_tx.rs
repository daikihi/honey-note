//! 書き込みトランザクションコンテキスト（`WriteTransaction`）。
//!
//! 不変条件（Invariants、設計仕様 §6.1 / §6.2）:
//! - 内部の `sqlx::Transaction<'c, Sqlite>` は非公開とし、呼び出し元へは
//!   `&mut SqliteConnection` の借用（`conn()`）のみを公開する。
//! - Commit / Rollback 権限は所有者である `TransactionManager` のみに限定し、
//!   Repository や UseCase が直接 Commit する抜け道を型レベルで禁止する。
//! - `ensure_commit_seq()` は同一 `WriteTransaction` 内で何度呼ばれても
//!   `db_transactions` への挿入を最大 1 回のみ行い、常に同一の `CommitSeq` を返す。

use crate::clock::JstDateTime;
use crate::domain::id::{CommitSeq, OperationId, TransactionId, UserId};
use crate::error::CoreError;
use crate::logging::LogContext;
use sqlx::{Sqlite, SqliteConnection, Transaction};

/// 所有者（`TransactionManager`）のみが Commit / Rollback できる書き込みトランザクションコンテキスト。
pub struct WriteTransaction<'c> {
    tx: Transaction<'c, Sqlite>,
    transaction_id: TransactionId,
    operation_id: OperationId,
    operation_name: String,
    actor_user_id: Option<UserId>,
    context: LogContext,
    started_at: JstDateTime,
    provisional_commit_seq: Option<CommitSeq>,
}

impl<'c> WriteTransaction<'c> {
    /// `TransactionManager` 内部専用のコンストラクタ。
    pub(crate) fn new(
        tx: Transaction<'c, Sqlite>,
        transaction_id: TransactionId,
        operation_id: OperationId,
        operation_name: String,
        actor_user_id: Option<UserId>,
        context: LogContext,
        started_at: JstDateTime,
    ) -> Self {
        Self {
            tx,
            transaction_id,
            operation_id,
            operation_name,
            actor_user_id,
            context,
            started_at,
            provisional_commit_seq: None,
        }
    }

    /// 書き込み SQL 実行用の SQLite 接続借用を返す（直接の `commit()` / `rollback()` は不可）。
    pub fn conn(&mut self) -> &mut SqliteConnection {
        &mut self.tx
    }

    /// この書き込み試行に割り当てられた `TransactionId` を返す。
    pub const fn transaction_id(&self) -> TransactionId {
        self.transaction_id
    }

    /// 実行中の業務操作 ID を返す。
    pub const fn operation_id(&self) -> OperationId {
        self.operation_id
    }

    /// 実行中の業務操作名を返す。
    pub fn operation_name(&self) -> &str {
        &self.operation_name
    }

    /// 操作実行ユーザー ID を返す（未認証時は `None`）。
    pub const fn actor_user_id(&self) -> Option<UserId> {
        self.actor_user_id
    }

    /// トランザクション開始時の JST タイムスタンプを返す。
    pub const fn started_at(&self) -> JstDateTime {
        self.started_at
    }

    /// 現在の `LogContext` を返す。
    pub fn context(&self) -> &LogContext {
        &self.context
    }

    /// 既に仮割当済みの `CommitSeq` があれば返す。
    pub const fn provisional_commit_seq(&self) -> Option<CommitSeq> {
        self.provisional_commit_seq
    }

    /// 同一トランザクション内で `db_transactions` へ 1 行挿入し、`CommitSeq` を 1 つ仮割当する。
    ///
    /// - 冪等性テーブル（`idempotency_keys.commit_seq` FK）など、トランザクション途中で
    ///   `CommitSeq` を参照したい Repository / UseCase から呼び出せる。
    /// - 同一トランザクション内で複数回呼び出しても 2 回目以降はキャッシュ済みの同一 `CommitSeq` を返す。
    /// - トランザクションが `ROLLBACK` された場合、`db_transactions` の挿入も自動的に巻き戻される。
    pub async fn ensure_commit_seq(&mut self) -> Result<CommitSeq, CoreError> {
        if let Some(existing) = self.provisional_commit_seq {
            return Ok(existing);
        }

        let tx_id_str: String = self.transaction_id.to_string();
        let op_id_str: String = self.operation_id.to_string();
        let actor_db_id: Option<i64> = self.actor_user_id.map(UserId::as_i64);
        let created_at_str: String = self.started_at.to_rfc3339_millis();

        let raw_seq: i64 = sqlx::query_scalar(
            "INSERT INTO db_transactions \
             (transaction_id, operation_id, operation_name, actor_user_id, created_at) \
             VALUES (?, ?, ?, ?, ?) \
             RETURNING commit_seq",
        )
        .bind(&tx_id_str)
        .bind(&op_id_str)
        .bind(&self.operation_name)
        .bind(actor_db_id)
        .bind(&created_at_str)
        .fetch_one(&mut *self.tx)
        .await
        .map_err(CoreError::from_sqlx)?;

        let commit_seq: CommitSeq =
            CommitSeq::from_db_i64(raw_seq, "db_transactions", "commit_seq")?;

        sqlx::query("UPDATE tx_runtime_context SET active_commit_seq = ? WHERE id = 1")
            .bind(raw_seq)
            .execute(&mut *self.tx)
            .await
            .map_err(CoreError::from_sqlx)?;

        self.provisional_commit_seq = Some(commit_seq);
        self.context = self.context.clone().with_commit_seq(commit_seq);
        Ok(commit_seq)
    }

    /// `TransactionManager` 内部専用：所有権を取り出して SQLx トランザクションを回収する。
    pub(crate) fn into_inner(self) -> Transaction<'c, Sqlite> {
        self.tx
    }
}
