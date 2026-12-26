//! Product / Variant 読取系ユースケース（所有権検証・監査ログ付き）。

use crate::domain::entity::{HoneyProduct, HoneyProductVariant};
use crate::domain::id::{OperationId, ProductId, UserId};
use crate::error::{AuthorizationError, CoreError, NotFoundError};
use crate::logging::LogContext;
use crate::persistence::{ProductRepository, TransactionManager, VariantRepository};
use crate::use_case::logging_helper::record_operation_failed;

/// ログイン中ユーザーが所有する商品一覧を取得する。
pub async fn list_owned_products(
    tx_manager: &TransactionManager,
    actor_user_id: UserId,
) -> Result<Vec<HoneyProduct>, CoreError> {
    let repo: ProductRepository = ProductRepository::new(tx_manager.pool().clone());
    repo.list_by_owner_without_transaction(actor_user_id).await
}

/// 指定 ID の商品を取得する（他ユーザー所有時は `operation.failed` を記録し `AuthorizationError` を返す）。
pub async fn get_owned_product(
    tx_manager: &TransactionManager,
    actor_user_id: UserId,
    base_context: LogContext,
    product_id: ProductId,
) -> Result<HoneyProduct, CoreError> {
    let op_context: LogContext = base_context
        .with_operation_id(OperationId::new_v4())
        .with_actor_user_id(actor_user_id);
    let repo: ProductRepository = ProductRepository::new(tx_manager.pool().clone());
    let product: HoneyProduct = match repo.find_by_id_without_transaction(product_id).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            let err: CoreError =
                CoreError::NotFound(NotFoundError::new("honey_product", "Honey product not found"));
            record_operation_failed(tx_manager, &op_context, "GetProduct", &err, false);
            return Err(err);
        }
        Err(err) => {
            record_operation_failed(tx_manager, &op_context, "GetProduct", &err, false);
            return Err(err);
        }
    };

    if product.owner_user_id() != actor_user_id {
        let err: CoreError = CoreError::Authorization(AuthorizationError::ownership_mismatch(
            "honey_product",
        ));
        record_operation_failed(tx_manager, &op_context, "GetProduct", &err, false);
        return Err(err);
    }

    Ok(product)
}

/// 指定商品のバリエーション一覧を取得する（親商品の実在・所有権を検証する）。
pub async fn list_owned_variants_for_product(
    tx_manager: &TransactionManager,
    actor_user_id: UserId,
    base_context: LogContext,
    product_id: ProductId,
) -> Result<Vec<HoneyProductVariant>, CoreError> {
    let op_context: LogContext = base_context
        .with_operation_id(OperationId::new_v4())
        .with_actor_user_id(actor_user_id);
    let product_repo: ProductRepository = ProductRepository::new(tx_manager.pool().clone());
    let product: HoneyProduct = match product_repo.find_by_id_without_transaction(product_id).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            let err: CoreError =
                CoreError::NotFound(NotFoundError::new("honey_product", "Honey product not found"));
            record_operation_failed(tx_manager, &op_context, "ListVariants", &err, false);
            return Err(err);
        }
        Err(err) => {
            record_operation_failed(tx_manager, &op_context, "ListVariants", &err, false);
            return Err(err);
        }
    };

    if product.owner_user_id() != actor_user_id {
        let err: CoreError = CoreError::Authorization(AuthorizationError::ownership_mismatch(
            "honey_product",
        ));
        record_operation_failed(tx_manager, &op_context, "ListVariants", &err, false);
        return Err(err);
    }

    let variant_repo: VariantRepository = VariantRepository::new(tx_manager.pool().clone());
    match variant_repo
        .list_by_product_without_transaction(product_id)
        .await
    {
        Ok(variants) => Ok(variants),
        Err(err) => {
            record_operation_failed(tx_manager, &op_context, "ListVariants", &err, false);
            Err(err)
        }
    }
}
