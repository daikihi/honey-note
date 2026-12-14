//! 書き込みトランザクションコンテキスト（`WriteTransaction`）。
//!
//! 不変条件（Invariants、設計仕様 §6.1 / §6.2）:
//! - 内部の `sqlx::Transaction<'c, Sqlite>` は非公開とし、呼び出し元へは
//!   `&mut SqliteConnection` の借用（`conn()`）のみを公開する。
//! - さらにコールバック実行中は `sqlite3_set_authorizer` により生 SQL の `COMMIT` / `ROLLBACK` /
//!   `SAVEPOINT` も SQLite エンジン層で物理拒否し、確定権限を `TransactionManager` のみに限定する。
//! - `ensure_commit_seq()` は同一 `WriteTransaction` 内で仮割当済みの `CommitSeq` を再利用する際も
//!   `db_transactions` の実在を再検証し、万一消失していれば `DataIntegrityError` で試行を中止する。

use crate::clock::JstDateTime;
use crate::domain::id::{CommitSeq, OperationId, TransactionId, UserId};
use crate::error::{CoreError, DataIntegrityError};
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

    /// 書き込み DML 実行用の SQLite 接続借用を返す（`COMMIT` / `ROLLBACK` / `SAVEPOINT` は authorizer で拒否される）。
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
    /// - 同一トランザクション内で再呼び出しされた場合は、キャッシュ済み `CommitSeq` に対応する
    ///   `db_transactions` 行が現在も実在することを再検証してから返す。
    /// - 万一該当行が消失していた場合は、別番号を再採番せず `DataIntegrityError` で中止する。
    pub async fn ensure_commit_seq(&mut self) -> Result<CommitSeq, CoreError> {
        if let Some(existing) = self.provisional_commit_seq {
            let seq_i64: i64 = existing.to_db_i64()?;
            let tx_id_str: String = self.transaction_id.to_string();
            let exists: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM db_transactions WHERE commit_seq = ? AND transaction_id = ?",
            )
            .bind(seq_i64)
            .bind(&tx_id_str)
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(CoreError::from_sqlx)?;

            if exists.is_some() {
                return Ok(existing);
            }

            return Err(CoreError::DataIntegrity(DataIntegrityError::new(
                "db_transactions",
                "commit_seq",
                format!(
                    "provisional commit_seq {} for transaction {} disappeared before commit",
                    existing, self.transaction_id
                ),
            )));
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
