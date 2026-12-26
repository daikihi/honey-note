//! `CreateHoneyBottles` ユースケース本体（原子作成・独立 Snapshot・連番採番・RequestID 冪等性）。
//!
//! 責務（T-12 / T-13）:
//! 1. `BEGIN IMMEDIATE` 内で `(owner_user_id, request_id)` の冪等性記録を照合する。
//!    - 同一 Fingerprint → `WriteAction::NoChange` で前回結果を返却（`replayed = true`, `CommitSeq` 不変）。
//!    - 異なる Fingerprint / 操作名 / バージョン → `ConflictError("IDEMPOTENCY_CONFLICT")`（HTTP 409）。
//! 2. `variant_id` と親 `product_id`（および任意の `beekeeper_id`）の実在・所有権を検証する。
//! 3. `user_bottle_sequences` から連続 N 個の連番を予約計算し、`CommitSeq` を仮採番した上で
//!    `operation.accepted`（方式 3B）を `RecoveryJournal` へ耐久同期する。
//! 4. 同一トランザクション内で N 本のボトル・N 件の独立 Snapshot・N 件の `honey_bottle_flowers`・
//!    `user_bottle_sequences` 高水位更新・`idempotency_keys` 記録を原子的に確定する。

use crate::clock::JstDateTime;
use crate::domain::command::{
    CommandFingerprint, CreateHoneyBottlesCommand, FINGERPRINT_VERSION_V1,
};
use crate::domain::entity::{HoneyBottle, HoneyProduct, HoneyProductVariant};
use crate::domain::id::{CommitSeq, OperationId, UserId};
use crate::domain::values::{HoneyProductName, SerialNumber};
use crate::error::{
    AuthorizationError, ConflictError, CoreError, DataIntegrityError, NotFoundError,
};
use crate::logging::{
    LogContext, LogEvent, OperationAcceptedPayload, OperationCompletedPayload,
    OperationReplayedPayload, OperationStartedPayload,
};
use crate::persistence::dao::{beekeeper_dao, PersistedBeekeeperSummary, PersistedIdempotencyKey};
use crate::persistence::{
    HoneyBottleRepository, IdempotencyRepository, ProductRepository, SequenceRepository,
    TransactionManager, VariantRepository, WriteAction, WriteExecutionResult, WriteTransaction,
};
use crate::use_case::create_honey_bottles::output::{
    CreateHoneyBottlesOutput, CreatedHoneyBottleItem,
};
use crate::use_case::logging_helper::record_operation_failed;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 業務操作名定数。
pub const CREATE_HONEY_BOTTLES_OPERATION: &str = "CreateHoneyBottles";

/// `idempotency_keys.response_json` へ保存する結果スナップショット。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredIdempotencyResponse {
    bottles: Vec<CreatedHoneyBottleItem>,
}

enum CreateBottlesTxOutcome {
    Created {
        bottles: Vec<CreatedHoneyBottleItem>,
    },
    Replayed {
        original_commit_seq: CommitSeq,
        bottles: Vec<CreatedHoneyBottleItem>,
    },
}

/// `CreateHoneyBottles` ユースケースを実行する。
pub async fn execute_create_honey_bottles(
    tx_manager: Arc<TransactionManager>,
    actor_user_id: UserId,
    base_context: LogContext,
    command: CreateHoneyBottlesCommand,
) -> Result<CreateHoneyBottlesOutput, CoreError> {
    let operation_id: OperationId = base_context
        .operation_id
        .unwrap_or_else(OperationId::new_v4);
    let op_context: LogContext = base_context
        .with_operation_id(operation_id)
        .with_actor_user_id(actor_user_id)
        .with_request_id(command.request_id());

    tx_manager.record_operational_event(
        &op_context,
        LogEvent::OperationStarted(OperationStartedPayload {
            operation_name: CREATE_HONEY_BOTTLES_OPERATION.to_string(),
        }),
    );

    let command_fingerprint: CommandFingerprint = match command.canonical_fingerprint_v1() {
        Ok(fp) => fp,
        Err(err) => {
            record_operation_failed(
                &tx_manager,
                &op_context,
                CREATE_HONEY_BOTTLES_OPERATION,
                &err,
                false,
            );
            return Err(err);
        }
    };

    let request_id = command.request_id();
    let tx_manager_for_cb: Arc<TransactionManager> = Arc::clone(&tx_manager);
    let cmd_for_cb: CreateHoneyBottlesCommand = command.clone();
    let fp_for_cb: CommandFingerprint = command_fingerprint.clone();

    let exec_result: Result<WriteExecutionResult<CreateBottlesTxOutcome>, CoreError> = tx_manager
        .execute_write(
            CREATE_HONEY_BOTTLES_OPERATION,
            op_context.clone(),
            move |wtx: &mut WriteTransaction<'_>| {
                Box::pin(async move {
                    // 1. 同一 (owner_user_id, request_id) の成功済み冪等性記録を照合する。
                    if let Some(existing) = IdempotencyRepository::find_in_transaction(
                        wtx,
                        actor_user_id,
                        cmd_for_cb.request_id(),
                    )
                    .await?
                    {
                        let same_operation: bool =
                            existing.operation_name == CREATE_HONEY_BOTTLES_OPERATION;
                        let same_version: bool =
                            existing.fingerprint_version == FINGERPRINT_VERSION_V1;
                        let same_fingerprint: bool = existing.command_fingerprint == fp_for_cb;

                        if !same_operation || !same_version || !same_fingerprint {
                            return Err(CoreError::Conflict(
                                ConflictError::new(
                                    "IDEMPOTENCY_CONFLICT",
                                    "Request conflicts with a previous request",
                                )
                                .with_field("request_id"),
                            ));
                        }

                        let stored: StoredIdempotencyResponse =
                            serde_json::from_str(&existing.response_json).map_err(|err| {
                                DataIntegrityError::new(
                                    format!(
                                        "idempotency_keys(owner_user_id={}, request_id={})",
                                        actor_user_id.as_i64(),
                                        cmd_for_cb.request_id()
                                    ),
                                    "response_json",
                                    format!("failed to decode stored idempotency response: {err}"),
                                )
                            })?;

                        let expected_count: usize = cmd_for_cb.quantity().get() as usize;
                        if stored.bottles.len() != expected_count {
                            return Err(DataIntegrityError::new(
                                format!(
                                    "idempotency_keys(owner_user_id={}, request_id={})",
                                    actor_user_id.as_i64(),
                                    cmd_for_cb.request_id()
                                ),
                                "response_json",
                                format!(
                                    "stored idempotency response bottle count {} does not match requested quantity {expected_count}",
                                    stored.bottles.len()
                                ),
                            )
                            .into());
                        }

                        return Ok(WriteAction::NoChange(CreateBottlesTxOutcome::Replayed {
                            original_commit_seq: existing.commit_seq,
                            bottles: stored.bottles,
                        }));
                    }

                    // 2. Variant・Product・任意 Beekeeper の実在と所有権を検証する。
                    let variant: HoneyProductVariant =
                        VariantRepository::find_by_id_in_transaction(wtx, cmd_for_cb.variant_id())
                            .await?
                            .ok_or_else(|| {
                                NotFoundError::new(
                                    "honey_product_variant",
                                    "Honey product variant not found",
                                )
                            })?;
                    if variant.owner_user_id() != actor_user_id {
                        return Err(CoreError::Authorization(
                            AuthorizationError::ownership_mismatch("honey_product_variant"),
                        ));
                    }

                    let product: HoneyProduct =
                        ProductRepository::find_by_id_in_transaction(wtx, variant.product_id())
                            .await?
                            .ok_or_else(|| {
                                DataIntegrityError::new(
                                    format!(
                                        "honey_product_variants(id={})",
                                        variant.id().as_i64()
                                    ),
                                    "product_id",
                                    "referenced honey_product row is missing",
                                )
                            })?;
                    if product.owner_user_id() != actor_user_id {
                        return Err(CoreError::Authorization(
                            AuthorizationError::ownership_mismatch("honey_product"),
                        ));
                    }

                    let (beekeeper_name_jp, beekeeper_name_en): (
                        Option<HoneyProductName>,
                        Option<HoneyProductName>,
                    ) = if let Some(bk_id) = product.beekeeper_id() {
                        let bk: PersistedBeekeeperSummary =
                            beekeeper_dao::find_beekeeper_summary_by_id(wtx.conn(), bk_id)
                                .await?
                                .ok_or_else(|| {
                                    DataIntegrityError::new(
                                        format!("honey_products(id={})", product.id().as_i64()),
                                        "beekeeper_id",
                                        "referenced beekeeper row is missing",
                                    )
                                })?;
                        if bk.owner_user_id() != actor_user_id {
                            return Err(CoreError::Authorization(
                                AuthorizationError::ownership_mismatch("beekeeper"),
                            ));
                        }
                        (Some(bk.name_jp().clone()), bk.name_en().cloned())
                    } else {
                        (None, None)
                    };

                    // 3. 連続 N 件の連番を予約計算し、CommitSeq を仮採番してから operation.accepted を耐久同期する。
                    let planned_serials: Vec<SerialNumber> =
                        SequenceRepository::plan_next_serials_in_transaction(
                            wtx,
                            actor_user_id,
                            cmd_for_cb.quantity(),
                        )
                        .await?;

                    let commit_seq: CommitSeq = wtx.ensure_commit_seq().await?;
                    tx_manager_for_cb.record_operation_accepted(
                        wtx.context(),
                        OperationAcceptedPayload {
                            operation_name: CREATE_HONEY_BOTTLES_OPERATION.to_string(),
                            fingerprint_version: Some(FINGERPRINT_VERSION_V1),
                            command_fingerprint: Some(fp_for_cb.as_str().to_string()),
                            normalized_command: cmd_for_cb.to_normalized_json(),
                        },
                    )?;

                    // 4. N 本のボトル＋独立 Snapshot＋花関連を挿入し、その後で連番高水位を前進させる。
                    let now: JstDateTime = wtx.started_at();
                    let mut created_items: Vec<CreatedHoneyBottleItem> =
                        Vec::with_capacity(planned_serials.len());

                    for serial in &planned_serials {
                        let bottle: HoneyBottle =
                            HoneyBottleRepository::insert_with_snapshot_in_transaction(
                                wtx,
                                actor_user_id,
                                &product,
                                &variant,
                                beekeeper_name_jp.clone(),
                                beekeeper_name_en.clone(),
                                *serial,
                                cmd_for_cb.purchase().clone(),
                                now,
                            )
                            .await?;
                        created_items.push(CreatedHoneyBottleItem {
                            id: bottle.id(),
                            serial_number: bottle.serial_number(),
                            display_management_number: bottle.display_management_number(),
                            created_at: bottle.created_at(),
                        });
                    }

                    let last_serial: SerialNumber = *planned_serials.last().ok_or_else(|| {
                        DataIntegrityError::new(
                            "CreateHoneyBottles",
                            "planned_serials",
                            "planned_serials must not be empty for NonZeroU32 quantity",
                        )
                    })?;
                    SequenceRepository::commit_last_serial_in_transaction(
                        wtx,
                        actor_user_id,
                        last_serial,
                        now,
                    )
                    .await?;

                    // 5. 同一トランザクション内で成功済み冪等性キーを記録する。
                    let stored_response: StoredIdempotencyResponse = StoredIdempotencyResponse {
                        bottles: created_items.clone(),
                    };
                    let response_json: String =
                        serde_json::to_string(&stored_response).map_err(|err| {
                            DataIntegrityError::new(
                                "CreateHoneyBottles",
                                "response_json",
                                format!("failed to serialize idempotency response: {err}"),
                            )
                        })?;

                    let idempotency_record: PersistedIdempotencyKey = PersistedIdempotencyKey {
                        owner_user_id: actor_user_id,
                        request_id: cmd_for_cb.request_id(),
                        operation_name: CREATE_HONEY_BOTTLES_OPERATION.to_string(),
                        fingerprint_version: FINGERPRINT_VERSION_V1,
                        command_fingerprint: fp_for_cb,
                        response_json,
                        commit_seq,
                        created_at: now,
                    };
                    IdempotencyRepository::insert_in_transaction(wtx, &idempotency_record).await?;

                    Ok(WriteAction::Commit(CreateBottlesTxOutcome::Created {
                        bottles: created_items,
                    }))
                })
            },
        )
        .await;

    match exec_result {
        Ok(res) => match res.value {
            CreateBottlesTxOutcome::Replayed {
                original_commit_seq,
                bottles,
            } => {
                let replay_ctx: LogContext = op_context
                    .clone()
                    .with_transaction_id(res.transaction_id)
                    .with_commit_seq(original_commit_seq);
                tx_manager.record_operational_event(
                    &replay_ctx,
                    LogEvent::OperationReplayed(OperationReplayedPayload {
                        operation_name: CREATE_HONEY_BOTTLES_OPERATION.to_string(),
                        original_commit_seq,
                        result_reference: Some(format!("request_id:{request_id}")),
                    }),
                );
                Ok(CreateHoneyBottlesOutput {
                    request_id,
                    replayed: true,
                    commit_seq: original_commit_seq,
                    bottles,
                })
            }
            CreateBottlesTxOutcome::Created { bottles } => {
                let commit_seq: CommitSeq = res.commit_seq.ok_or_else(|| {
                    DataIntegrityError::new(
                        "CreateHoneyBottles",
                        "commit_seq",
                        "committed CreateHoneyBottles must carry commit_seq",
                    )
                })?;
                let result_ids: Vec<i64> = bottles.iter().map(|item| item.id.as_i64()).collect();
                let done_ctx: LogContext = op_context
                    .clone()
                    .with_transaction_id(res.transaction_id)
                    .with_commit_seq(commit_seq);
                tx_manager.record_operational_event(
                    &done_ctx,
                    LogEvent::OperationCompleted(OperationCompletedPayload {
                        operation_name: CREATE_HONEY_BOTTLES_OPERATION.to_string(),
                        commit_seq: Some(commit_seq),
                        outcome: res.outcome,
                        result_ids,
                    }),
                );
                Ok(CreateHoneyBottlesOutput {
                    request_id,
                    replayed: false,
                    commit_seq,
                    bottles,
                })
            }
        },
        Err(err) => {
            record_operation_failed(
                &tx_manager,
                &op_context,
                CREATE_HONEY_BOTTLES_OPERATION,
                &err,
                true,
            );
            Err(err)
        }
    }
}
