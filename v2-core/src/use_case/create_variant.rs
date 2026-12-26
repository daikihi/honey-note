//! `CreateVariant` ユースケース（商品バリエーション新規作成）。
//!
//! 責務:
//! - 親 `product_id` の実在・所有者一致を検証する。
//! - `TransactionManager::execute_write` 経由で `operation.accepted`（3B）耐久同期後に
//!   `honey_product_variants` を作成する。

use crate::clock::JstDateTime;
use crate::domain::command::CreateVariantCommand;
use crate::domain::entity::{HoneyProduct, HoneyProductVariant};
use crate::domain::id::{CommitSeq, OperationId, UserId, VariantId};
use crate::error::{AuthorizationError, CoreError, DataIntegrityError, NotFoundError};
use crate::logging::{
    LogContext, LogEvent, OperationAcceptedPayload, OperationCompletedPayload,
    OperationStartedPayload,
};
use crate::persistence::{
    ProductRepository, TransactionManager, VariantRepository, WriteAction, WriteExecutionResult,
    WriteTransaction,
};
use crate::use_case::logging_helper::record_operation_failed;
use std::sync::Arc;

/// 業務操作名定数。
pub const CREATE_VARIANT_OPERATION: &str = "CreateVariant";

/// `CreateVariant` ユースケースの実行結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateVariantOutput {
    pub variant: HoneyProductVariant,
    pub commit_seq: CommitSeq,
}

/// `CreateVariant` ユースケースを実行する。
pub async fn execute_create_variant(
    tx_manager: Arc<TransactionManager>,
    actor_user_id: UserId,
    base_context: LogContext,
    command: CreateVariantCommand,
) -> Result<CreateVariantOutput, CoreError> {
    let operation_id: OperationId = base_context
        .operation_id
        .unwrap_or_else(OperationId::new_v4);
    let op_context: LogContext = base_context
        .with_operation_id(operation_id)
        .with_actor_user_id(actor_user_id);

    tx_manager.record_operational_event(
        &op_context,
        LogEvent::OperationStarted(OperationStartedPayload {
            operation_name: CREATE_VARIANT_OPERATION.to_string(),
        }),
    );

    let tx_manager_for_cb: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let cmd_for_cb: CreateVariantCommand = command.clone();

    let exec_result: Result<WriteExecutionResult<HoneyProductVariant>, CoreError> = tx_manager
        .execute_write(
            CREATE_VARIANT_OPERATION,
            op_context.clone(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let product: HoneyProduct =
                        ProductRepository::find_by_id_in_transaction(wtx, cmd_for_cb.product_id())
                            .await?
                            .ok_or_else(|| {
                                NotFoundError::new("honey_product", "Honey product not found")
                            })?;
                    if product.owner_user_id() != actor_user_id {
                        return Err(CoreError::Authorization(
                            AuthorizationError::ownership_mismatch("honey_product"),
                        ));
                    }

                    let _commit_seq: CommitSeq = wtx.ensure_commit_seq().await?;
                    tx_manager_for_cb.record_operation_accepted(
                        wtx.context(),
                        OperationAcceptedPayload {
                            operation_name: CREATE_VARIANT_OPERATION.to_string(),
                            fingerprint_version: None,
                            command_fingerprint: None,
                            normalized_command: cmd_for_cb.to_normalized_json(),
                        },
                    )?;

                    let now: JstDateTime = wtx.started_at();
                    let variant_id: VariantId = VariantRepository::insert_in_transaction(
                        wtx,
                        actor_user_id,
                        &cmd_for_cb,
                        now,
                    )
                    .await?;

                    let variant: HoneyProductVariant = HoneyProductVariant::new(
                        variant_id,
                        actor_user_id,
                        cmd_for_cb.product_id(),
                        cmd_for_cb.variant_label().cloned(),
                        cmd_for_cb.harvest_year(),
                        cmd_for_cb.volume_grams(),
                        cmd_for_cb.note().cloned(),
                        now,
                        now,
                    )?;

                    Ok(WriteAction::Commit(variant))
                })
            },
        )
        .await;

    match exec_result {
        Ok(res) => {
            let commit_seq: CommitSeq = res.commit_seq.ok_or_else(|| {
                DataIntegrityError::new(
                    CREATE_VARIANT_OPERATION,
                    "commit_seq",
                    "committed CreateVariant must carry commit_seq",
                )
            })?;
            let done_ctx: LogContext = op_context
                .clone()
                .with_transaction_id(res.transaction_id)
                .with_commit_seq(commit_seq);
            tx_manager.record_operational_event(
                &done_ctx,
                LogEvent::OperationCompleted(OperationCompletedPayload {
                    operation_name: CREATE_VARIANT_OPERATION.to_string(),
                    commit_seq: Some(commit_seq),
                    outcome: res.outcome,
                    result_ids: vec![res.value.id().as_i64()],
                }),
            );
            Ok(CreateVariantOutput {
                variant: res.value,
                commit_seq,
            })
        }
        Err(err) => {
            record_operation_failed(
                &tx_manager,
                &op_context,
                CREATE_VARIANT_OPERATION,
                &err,
                true,
            );
            Err(err)
        }
    }
}
