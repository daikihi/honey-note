//! `CreateProduct` ユースケース（商品マスター新規作成）。
//!
//! 責務:
//! - 任意指定の `beekeeper_id` および `flower_ids` の実在・所有者一致を検証する。
//! - `TransactionManager::execute_write` 経由で `operation.accepted`（3B）耐久同期後に
//!   `honey_products` / `honey_product_flowers` を原子的に作成する。

use crate::clock::JstDateTime;
use crate::domain::command::CreateProductCommand;
use crate::domain::entity::HoneyProduct;
use crate::domain::id::{CommitSeq, OperationId, ProductId, UserId};
use crate::error::{AuthorizationError, CoreError, DataIntegrityError, NotFoundError};
use crate::logging::{
    LogContext, LogEvent, OperationAcceptedPayload, OperationCompletedPayload,
    OperationStartedPayload,
};
use crate::persistence::dao::{beekeeper_dao, flower_dao, PersistedBeekeeperSummary};
use crate::persistence::{
    ProductRepository, TransactionManager, WriteAction, WriteExecutionResult, WriteTransaction,
};
use crate::use_case::logging_helper::record_operation_failed;
use std::sync::Arc;

/// 業務操作名定数。
pub const CREATE_PRODUCT_OPERATION: &str = "CreateProduct";

/// `CreateProduct` ユースケースの実行結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateProductOutput {
    pub product: HoneyProduct,
    pub commit_seq: CommitSeq,
}

/// `CreateProduct` ユースケースを実行する。
pub async fn execute_create_product(
    tx_manager: Arc<TransactionManager>,
    actor_user_id: UserId,
    base_context: LogContext,
    command: CreateProductCommand,
) -> Result<CreateProductOutput, CoreError> {
    let operation_id: OperationId = base_context
        .operation_id
        .unwrap_or_else(OperationId::new_v4);
    let op_context: LogContext = base_context
        .with_operation_id(operation_id)
        .with_actor_user_id(actor_user_id);

    tx_manager.record_operational_event(
        &op_context,
        LogEvent::OperationStarted(OperationStartedPayload {
            operation_name: CREATE_PRODUCT_OPERATION.to_string(),
        }),
    );

    let tx_manager_for_cb: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let cmd_for_cb: CreateProductCommand = command.clone();

    let exec_result: Result<WriteExecutionResult<HoneyProduct>, CoreError> = tx_manager
        .execute_write(
            CREATE_PRODUCT_OPERATION,
            op_context.clone(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    if let Some(bk_id) = cmd_for_cb.beekeeper_id() {
                        let bk: PersistedBeekeeperSummary =
                            beekeeper_dao::find_beekeeper_summary_by_id(wtx.conn(), bk_id)
                                .await?
                                .ok_or_else(|| {
                                    NotFoundError::new("beekeeper", "Beekeeper not found")
                                })?;
                        if bk.owner_user_id() != actor_user_id {
                            return Err(CoreError::Authorization(
                                AuthorizationError::ownership_mismatch("beekeeper"),
                            ));
                        }
                    }

                    for flower_id in cmd_for_cb.flower_ids() {
                        let flower_owner: UserId =
                            flower_dao::find_flower_owner_by_id(wtx.conn(), *flower_id)
                                .await?
                                .ok_or_else(|| {
                                    NotFoundError::new("flower", "Flower not found")
                                })?;
                        if flower_owner != actor_user_id {
                            return Err(CoreError::Authorization(
                                AuthorizationError::ownership_mismatch("flower"),
                            ));
                        }
                    }

                    let _commit_seq: CommitSeq = wtx.ensure_commit_seq().await?;
                    tx_manager_for_cb.record_operation_accepted(
                        wtx.context(),
                        OperationAcceptedPayload {
                            operation_name: CREATE_PRODUCT_OPERATION.to_string(),
                            fingerprint_version: None,
                            command_fingerprint: None,
                            normalized_command: cmd_for_cb.to_normalized_json(),
                        },
                    )?;

                    let now: JstDateTime = wtx.started_at();
                    let product_id: ProductId = ProductRepository::insert_in_transaction(
                        wtx,
                        actor_user_id,
                        &cmd_for_cb,
                        now,
                    )
                    .await?;

                    let product: HoneyProduct = HoneyProduct::new(
                        product_id,
                        actor_user_id,
                        cmd_for_cb.name_jp().clone(),
                        cmd_for_cb.name_en().cloned(),
                        cmd_for_cb.beekeeper_id(),
                        cmd_for_cb.honey_type().cloned(),
                        cmd_for_cb.origin_country().cloned(),
                        cmd_for_cb.origin_region().cloned(),
                        cmd_for_cb.origin_city().cloned(),
                        cmd_for_cb.flower_ids().to_vec(),
                        cmd_for_cb.note().cloned(),
                        now,
                        now,
                    )?;

                    Ok(WriteAction::Commit(product))
                })
            },
        )
        .await;

    match exec_result {
        Ok(res) => {
            let commit_seq: CommitSeq = res.commit_seq.ok_or_else(|| {
                DataIntegrityError::new(
                    CREATE_PRODUCT_OPERATION,
                    "commit_seq",
                    "committed CreateProduct must carry commit_seq",
                )
            })?;
            let done_ctx: LogContext = op_context
                .clone()
                .with_transaction_id(res.transaction_id)
                .with_commit_seq(commit_seq);
            tx_manager.record_operational_event(
                &done_ctx,
                LogEvent::OperationCompleted(OperationCompletedPayload {
                    operation_name: CREATE_PRODUCT_OPERATION.to_string(),
                    commit_seq: Some(commit_seq),
                    outcome: res.outcome,
                    result_ids: vec![res.value.id().as_i64()],
                }),
            );
            Ok(CreateProductOutput {
                product: res.value,
                commit_seq,
            })
        }
        Err(err) => {
            record_operation_failed(
                &tx_manager,
                &op_context,
                CREATE_PRODUCT_OPERATION,
                &err,
                true,
            );
            Err(err)
        }
    }
}
