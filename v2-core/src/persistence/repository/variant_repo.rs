//! 商品バリエーションリポジトリ（`VariantRepository`）。

use crate::clock::JstDateTime;
use crate::domain::command::CreateVariantCommand;
use crate::domain::entity::HoneyProductVariant;
use crate::domain::id::{ProductId, UserId, VariantId};
use crate::error::CoreError;
use crate::persistence::dao::variant_dao;
use crate::persistence::transaction::WriteTransaction;
use sqlx::SqlitePool;

/// `honey_product_variants` 向けリポジトリ。
#[derive(Debug, Clone)]
pub struct VariantRepository {
    pool: SqlitePool,
}

impl VariantRepository {
    /// `SqlitePool` から `VariantRepository` を生成する。
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// 既存トランザクション内で新規バリエーションを登録し、`VariantId` を返す。
    pub async fn insert_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        owner_user_id: UserId,
        cmd: &CreateVariantCommand,
        now: JstDateTime,
    ) -> Result<VariantId, CoreError> {
        variant_dao::insert_variant(wtx.conn(), owner_user_id, cmd, now).await
    }

    /// 既存トランザクション内で主キー `id` によりバリエーションを 1 件取得する。
    pub async fn find_by_id_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        variant_id: VariantId,
    ) -> Result<Option<HoneyProductVariant>, CoreError> {
        variant_dao::find_variant_by_id(wtx.conn(), variant_id).await
    }

    /// トランザクション外で主キー `id` によりバリエーションを 1 件取得する。
    pub async fn find_by_id_without_transaction(
        &self,
        variant_id: VariantId,
    ) -> Result<Option<HoneyProductVariant>, CoreError> {
        variant_dao::find_variant_by_id(&self.pool, variant_id).await
    }

    /// トランザクション外で商品 ID に紐づくバリエーション一覧を `id ASC` で取得する。
    pub async fn list_by_product_without_transaction(
        &self,
        product_id: ProductId,
    ) -> Result<Vec<HoneyProductVariant>, CoreError> {
        variant_dao::list_variants_by_product(&self.pool, product_id).await
    }
}
