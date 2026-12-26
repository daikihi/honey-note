//! 商品マスターリポジトリ（`ProductRepository`）。
//!
//! 責務:
//! - `*_in_transaction`（書き込みトランザクション参加）と `*_without_transaction`（単発読取）を
//!   命名規約（§6.1）に沿って明確に分離する。

use crate::clock::JstDateTime;
use crate::domain::command::CreateProductCommand;
use crate::domain::entity::HoneyProduct;
use crate::domain::id::{ProductId, UserId};
use crate::error::CoreError;
use crate::persistence::dao::product_dao;
use crate::persistence::transaction::WriteTransaction;
use sqlx::pool::PoolConnection;
use sqlx::{Sqlite, SqlitePool};

/// `honey_products` 向けリポジトリ。
#[derive(Debug, Clone)]
pub struct ProductRepository {
    pool: SqlitePool,
}

impl ProductRepository {
    /// `SqlitePool` から `ProductRepository` を生成する。
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// 既存トランザクション内で新規商品を登録し、`ProductId` を返す。
    pub async fn insert_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        owner_user_id: UserId,
        cmd: &CreateProductCommand,
        now: JstDateTime,
    ) -> Result<ProductId, CoreError> {
        product_dao::insert_product(wtx.conn(), owner_user_id, cmd, now).await
    }

    /// 既存トランザクション内で主キー `id` により商品を 1 件取得する。
    pub async fn find_by_id_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        product_id: ProductId,
    ) -> Result<Option<HoneyProduct>, CoreError> {
        product_dao::find_product_by_id(wtx.conn(), product_id).await
    }

    /// トランザクション外で主キー `id` により商品を 1 件取得する。
    pub async fn find_by_id_without_transaction(
        &self,
        product_id: ProductId,
    ) -> Result<Option<HoneyProduct>, CoreError> {
        let mut conn: PoolConnection<Sqlite> =
            self.pool.acquire().await.map_err(CoreError::from_sqlx)?;
        product_dao::find_product_by_id(&mut conn, product_id).await
    }

    /// トランザクション外で所有ユーザーの商品一覧を `id ASC` で取得する。
    pub async fn list_by_owner_without_transaction(
        &self,
        owner_user_id: UserId,
    ) -> Result<Vec<HoneyProduct>, CoreError> {
        let mut conn: PoolConnection<Sqlite> =
            self.pool.acquire().await.map_err(CoreError::from_sqlx)?;
        product_dao::list_products_by_owner(&mut conn, owner_user_id).await
    }
}
