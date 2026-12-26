//! 冪等性キーリポジトリ（`IdempotencyRepository`）。

use crate::domain::id::{RequestId, UserId};
use crate::error::CoreError;
use crate::persistence::dao::idempotency_dao::{self, PersistedIdempotencyKey};
use crate::persistence::transaction::WriteTransaction;

/// `idempotency_keys` 向けリポジトリ。
#[derive(Debug, Clone, Copy, Default)]
pub struct IdempotencyRepository;

impl IdempotencyRepository {
    /// 既存トランザクション内で `(owner_user_id, request_id)` の成功済み冪等性記録を検索する。
    pub async fn find_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        owner_user_id: UserId,
        request_id: RequestId,
    ) -> Result<Option<PersistedIdempotencyKey>, CoreError> {
        idempotency_dao::find_idempotency_key(wtx.conn(), owner_user_id, request_id).await
    }

    /// 既存トランザクション内で成功済み冪等性記録を保存する。
    pub async fn insert_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        record: &PersistedIdempotencyKey,
    ) -> Result<(), CoreError> {
        idempotency_dao::insert_idempotency_key(wtx.conn(), record).await
    }
}
