//! Bottle 読取系ユースケース（所有権検証・監査ログ付き）。

use crate::domain::entity::HoneyBottle;
use crate::domain::id::{HoneyBottleId, OperationId, UserId};
use crate::error::{AuthorizationError, CoreError, NotFoundError};
use crate::logging::LogContext;
use crate::persistence::{HoneyBottleRepository, TransactionManager};
use crate::use_case::logging_helper::record_operation_failed;

/// ログイン中ユーザーが所有するボトル一覧を取得する。
pub async fn list_owned_bottles(
    tx_manager: &TransactionManager,
    actor_user_id: UserId,
) -> Result<Vec<HoneyBottle>, CoreError> {
    let repo: HoneyBottleRepository = HoneyBottleRepository::new(tx_manager.pool().clone());
    repo.list_by_owner_without_transaction(actor_user_id).await
}

/// 指定 ID のボトル詳細を取得する（他ユーザー所有時は `operation.failed` を記録し `AuthorizationError` を返す）。
pub async fn get_owned_bottle(
    tx_manager: &TransactionManager,
    actor_user_id: UserId,
    base_context: LogContext,
    bottle_id: HoneyBottleId,
) -> Result<HoneyBottle, CoreError> {
    let op_context: LogContext = base_context
        .with_operation_id(OperationId::new_v4())
        .with_actor_user_id(actor_user_id);
    let repo: HoneyBottleRepository = HoneyBottleRepository::new(tx_manager.pool().clone());
    let bottle: HoneyBottle = match repo.find_by_id_without_transaction(bottle_id).await {
        Ok(Some(b)) => b,
        Ok(None) => {
            let err: CoreError =
                CoreError::NotFound(NotFoundError::new("honey_bottle", "Honey bottle not found"));
            record_operation_failed(tx_manager, &op_context, "GetBottle", &err, false);
            return Err(err);
        }
        Err(err) => {
            record_operation_failed(tx_manager, &op_context, "GetBottle", &err, false);
            return Err(err);
        }
    };

    if bottle.owner_user_id() != actor_user_id {
        let err: CoreError =
            CoreError::Authorization(AuthorizationError::ownership_mismatch("honey_bottle"));
        record_operation_failed(tx_manager, &op_context, "GetBottle", &err, false);
        return Err(err);
    }

    Ok(bottle)
}
