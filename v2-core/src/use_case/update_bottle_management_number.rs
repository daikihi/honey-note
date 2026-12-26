//! `UpdateBottleManagementNumber` ユースケース（任意管理番号の設定・解除）。
//!
//! 責務（T-06 / T-14）:
//! - ボトルの実在・所有者一致を検証する。
//! - `Archived` ボトルへの更新は `ConflictError("ARCHIVED_BOTTLE_IMMUTABLE")` で拒否する。
//! - 同一ユーザー内の重複（`UNIQUE(owner_user_id, user_management_number)` 違反）を
//!   `ConflictError("DUPLICATE_USER_MANAGEMENT_NUMBER")` へ変換して内部 DB 制約名を隠蔽する。
//! - 現在値と完全一致する場合は `WriteAction::NoChange` とし `updated_at`・`CommitSeq` を進めない。

use crate::clock::JstDateTime;
use crate::domain::command::UpdateBottleManagementNumberCommand;
use crate::domain::entity::{BottleStatus, HoneyBottle};
use crate::domain::id::{CommitSeq, OperationId, UserId};
use crate::error::{
    AuthorizationError, ConflictError, CoreError, DbConstraintKind, NotFoundError,
};
use crate::logging::{
    LogContext, LogEvent, OperationAcceptedPayload, OperationCompletedPayload,
    OperationStartedPayload,
};
use crate::persistence::{
    HoneyBottleRepository, TransactionManager, WriteAction, WriteExecutionResult, WriteTransaction,
};
use crate::use_case::archive_bottle::BottleStateTransitionOutput;
use crate::use_case::logging_helper::record_operation_failed;
use std::sync::Arc;

/// 業務操作名定数。
pub const UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION: &str = "UpdateBottleManagementNumber";

/// `UpdateBottleManagementNumber` ユースケースを実行する。
pub async fn execute_update_bottle_management_number(
    tx_manager: Arc<TransactionManager>,
    actor_user_id: UserId,
    base_context: LogContext,
    command: UpdateBottleManagementNumberCommand,
) -> Result<BottleStateTransitionOutput, CoreError> {
    let operation_id: OperationId = base_context
        .operation_id
        .unwrap_or_else(OperationId::new_v4);
    let op_context: LogContext = base_context
        .with_operation_id(operation_id)
        .with_actor_user_id(actor_user_id);

    tx_manager.record_operational_event(
        &op_context,
        LogEvent::OperationStarted(OperationStartedPayload {
            operation_name: UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION.to_string(),
        }),
    );

    let tx_manager_for_cb: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let cmd_for_cb: UpdateBottleManagementNumberCommand = command.clone();

    let exec_result: Result<WriteExecutionResult<(HoneyBottle, bool)>, CoreError> = tx_manager
        .execute_write(
            UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION,
            op_context.clone(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    let mut bottle: HoneyBottle =
                        HoneyBottleRepository::find_by_id_in_transaction(wtx, cmd_for_cb.bottle_id())
                            .await?
                            .ok_or_else(|| {
                                NotFoundError::new("honey_bottle", "Honey bottle not found")
                            })?;
                    if bottle.owner_user_id() != actor_user_id {
                        return Err(CoreError::Authorization(
                            AuthorizationError::ownership_mismatch("honey_bottle"),
                        ));
                    }

                    if bottle.status() == BottleStatus::Archived {
                        return Err(CoreError::Conflict(
                            ConflictError::new(
                                "ARCHIVED_BOTTLE_IMMUTABLE",
                                "Archived honey bottle cannot be edited",
                            )
                            .with_field("archived_at"),
                        ));
                    }

                    if bottle.user_management_number() == cmd_for_cb.user_management_number() {
                        return Ok(WriteAction::NoChange((bottle, false)));
                    }

                    // 書き込みロック取得後に共通 Clock から更新時刻を採取し、並行実行時の時刻逆転を防ぐ。
                    let now: JstDateTime = tx_manager_for_cb.clock().now();
                    bottle.update_user_management_number(
                        cmd_for_cb.user_management_number().cloned(),
                        now,
                    )?;

                    let _commit_seq: CommitSeq = wtx.ensure_commit_seq().await?;
                    tx_manager_for_cb.record_operation_accepted(
                        wtx.context(),
                        OperationAcceptedPayload {
                            operation_name: UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION.to_string(),
                            fingerprint_version: None,
                            command_fingerprint: None,
                            normalized_command: cmd_for_cb.to_normalized_json(),
                        },
                    )?;

                    HoneyBottleRepository::update_management_number_in_transaction(
                        wtx,
                        bottle.id(),
                        bottle.user_management_number(),
                        bottle.updated_at(),
                    )
                    .await
                    .map_err(|err: CoreError| match err {
                        CoreError::DbConstraint(db_err)
                            if db_err.kind == DbConstraintKind::Unique =>
                        {
                            CoreError::Conflict(
                                ConflictError::new(
                                    "DUPLICATE_USER_MANAGEMENT_NUMBER",
                                    "User management number is already in use",
                                )
                                .with_field("user_management_number"),
                            )
                        }
                        other => other,
                    })?;

                    Ok(WriteAction::Commit((bottle, true)))
                })
            },
        )
        .await;

    match exec_result {
        Ok(res) => {
            let (bottle, changed): (HoneyBottle, bool) = res.value;
            let mut done_ctx: LogContext =
                op_context.clone().with_transaction_id(res.transaction_id);
            if let Some(seq) = res.commit_seq {
                done_ctx = done_ctx.with_commit_seq(seq);
            }
            tx_manager.record_operational_event(
                &done_ctx,
                LogEvent::OperationCompleted(OperationCompletedPayload {
                    operation_name: UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION.to_string(),
                    commit_seq: res.commit_seq,
                    outcome: res.outcome,
                    result_ids: vec![bottle.id().as_i64()],
                }),
            );
            Ok(BottleStateTransitionOutput {
                bottle,
                changed,
                commit_seq: res.commit_seq,
            })
        }
        Err(err) => {
            record_operation_failed(
                &tx_manager,
                &op_context,
                UPDATE_BOTTLE_MANAGEMENT_NUMBER_OPERATION,
                &err,
                true,
            );
            Err(err)
        }
    }
}
