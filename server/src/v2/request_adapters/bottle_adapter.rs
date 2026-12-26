//! Bottle 向け Presentation 層 `RequestAdapter` およびレスポンス変換。
//!
//! 責務（3 層バリデーション原則・Phase 0 §4.2 合意）:
//! - HTTP API 固有の上限（`CreateHoneyBottles` の `quantity <= 10`）および `quantity == 0` を
//!   Presentation 層で `400 Bad Request`（`DTO_VALIDATION_ERROR`, `field = "quantity"`）として拒否する。
//! - 検証済み `CreateHoneyBottlesCommand`（`quantity: NonZeroU32`）・`UpdateBottleManagementNumberCommand` へ変換する。

use crate::v2::error::V2ApiError;
use common_type::v2::bottle::{
    V2BottleDetailResponse, V2BottleProductSnapshotResponse, V2BottleStateTransitionResponse,
    V2CreateHoneyBottlesRequest, V2CreateHoneyBottlesResponse, V2CreatedBottleItem,
    V2PurchaseInfoRequest, V2PurchaseInfoResponse, V2UpdateManagementNumberRequest,
};
use std::num::NonZeroU32;
use v2_core::domain::command::{CreateHoneyBottlesCommand, UpdateBottleManagementNumberCommand};
use v2_core::domain::entity::{BottleStatus, HoneyBottle, HoneyBottleProductSnapshot, PurchaseInfo};
use v2_core::domain::id::{HoneyBottleId, RequestId, VariantId};
use v2_core::domain::values::{PurchaseDate, PurchasePlace, UserManagementNumber};
use v2_core::use_case::{BottleStateTransitionOutput, CreateHoneyBottlesOutput};

/// HTTP API 1 リクエストあたりの `CreateHoneyBottles` 最大本数（Phase 0 §4.2 確定値）。
pub const MAX_CREATE_BOTTLES_QUANTITY_PER_REQUEST: u32 = 10;

/// パスパラメータ `bottle_id` を検証して `HoneyBottleId` へ変換する。
pub fn parse_bottle_id(raw: i64, http_request_id: &str) -> Result<HoneyBottleId, V2ApiError> {
    HoneyBottleId::new(raw).map_err(|err| {
        V2ApiError::from_adapter_validation(err, http_request_id).with_field("bottle_id")
    })
}

/// `V2CreateHoneyBottlesRequest` を API 上限検証＋正規化済み `CreateHoneyBottlesCommand` へ変換する。
pub fn adapt_create_honey_bottles_request(
    dto: V2CreateHoneyBottlesRequest,
    http_request_id: &str,
) -> Result<CreateHoneyBottlesCommand, V2ApiError> {
    let request_id: RequestId = RequestId::parse_str(&dto.request_id).map_err(|err| {
        V2ApiError::from_adapter_validation(err, http_request_id).with_field("request_id")
    })?;

    let variant_id: VariantId = VariantId::new(dto.variant_id).map_err(|err| {
        V2ApiError::from_adapter_validation(err, http_request_id).with_field("variant_id")
    })?;

    if dto.quantity == 0 {
        return Err(V2ApiError::bad_request(
            "QUANTITY_MUST_BE_POSITIVE",
            "Quantity must be between 1 and 10",
            http_request_id,
        )
        .with_field("quantity"));
    }
    if dto.quantity > MAX_CREATE_BOTTLES_QUANTITY_PER_REQUEST {
        return Err(V2ApiError::bad_request(
            "QUANTITY_TOO_LARGE",
            "Quantity must be between 1 and 10",
            http_request_id,
        )
        .with_field("quantity"));
    }
    let quantity: NonZeroU32 = NonZeroU32::new(dto.quantity).expect("checked quantity >= 1");

    let purchase: PurchaseInfo = match dto.purchase {
        Some(p) => adapt_purchase_info(p, http_request_id)?,
        None => PurchaseInfo::default(),
    };

    Ok(CreateHoneyBottlesCommand::new(
        request_id, variant_id, quantity, purchase,
    ))
}

/// `V2UpdateManagementNumberRequest` を検証済み `UpdateBottleManagementNumberCommand` へ変換する。
pub fn adapt_update_management_number_request(
    bottle_id: HoneyBottleId,
    dto: V2UpdateManagementNumberRequest,
    http_request_id: &str,
) -> Result<UpdateBottleManagementNumberCommand, V2ApiError> {
    let mgmt: Option<UserManagementNumber> = match dto.user_management_number {
        Some(raw) => Some(UserManagementNumber::from_input(&raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id)
                .with_field("user_management_number")
        })?),
        None => None,
    };
    Ok(UpdateBottleManagementNumberCommand::new(bottle_id, mgmt))
}

/// `CreateHoneyBottlesOutput` を `V2CreateHoneyBottlesResponse` へ変換する。
pub fn to_create_bottles_response(out: &CreateHoneyBottlesOutput) -> V2CreateHoneyBottlesResponse {
    let bottles: Vec<V2CreatedBottleItem> = out
        .bottles
        .iter()
        .map(|item| V2CreatedBottleItem {
            id: item.id.as_i64(),
            serial_number: item.serial_number.as_u64(),
            display_management_number: item.display_management_number.clone(),
            created_at: item.created_at.to_rfc3339_millis(),
        })
        .collect();

    V2CreateHoneyBottlesResponse {
        request_id: out.request_id.to_hyphenated_lower(),
        replayed: out.replayed,
        commit_seq: out.commit_seq.as_u64(),
        bottles,
    }
}

/// `HoneyBottle` を `V2BottleDetailResponse` へ変換する。
pub fn to_bottle_detail_response(bottle: &HoneyBottle) -> V2BottleDetailResponse {
    let status_str: &str = match bottle.status() {
        BottleStatus::Active => "active",
        BottleStatus::Archived => "archived",
    };
    let snap: &HoneyBottleProductSnapshot = bottle.product_snapshot();

    V2BottleDetailResponse {
        id: bottle.id().as_i64(),
        product_id: bottle.product_id().as_i64(),
        variant_id: bottle.variant_id().as_i64(),
        serial_number: bottle.serial_number().as_u64(),
        display_management_number: bottle.display_management_number(),
        user_management_number: bottle
            .user_management_number()
            .map(|v| v.as_str().to_string()),
        status: status_str.to_string(),
        purchase: V2PurchaseInfoResponse {
            purchased_on: bottle
                .purchase()
                .purchased_on
                .map(PurchaseDate::to_yyyy_mm_dd),
            purchase_place: bottle
                .purchase()
                .purchase_place
                .as_ref()
                .map(|v| v.as_str().to_string()),
        },
        archived_at: bottle.archived_at().map(|ts| ts.to_rfc3339_millis()),
        created_at: bottle.created_at().to_rfc3339_millis(),
        updated_at: bottle.updated_at().to_rfc3339_millis(),
        product_snapshot: V2BottleProductSnapshotResponse {
            name_jp: snap.name_jp().as_str().to_string(),
            name_en: snap.name_en().map(|v| v.as_str().to_string()),
            beekeeper_name_jp: snap.beekeeper_name_jp().map(|v| v.as_str().to_string()),
            beekeeper_name_en: snap.beekeeper_name_en().map(|v| v.as_str().to_string()),
            honey_type: snap.honey_type().map(|v| v.as_str().to_string()),
            origin_country: snap.origin_country().map(|v| v.as_str().to_string()),
            origin_region: snap.origin_region().map(|v| v.as_str().to_string()),
            origin_city: snap.origin_city().map(|v| v.as_str().to_string()),
            flower_ids: snap.flower_ids().iter().map(|id| id.as_i64()).collect(),
            variant_label: snap.variant_label().map(|v| v.as_str().to_string()),
            harvest_year: snap.harvest_year().map(|v| v.as_u16()),
            volume_grams: snap.volume_grams().map(|v| v.as_u32()),
            product_note: snap.product_note().map(|v| v.as_str().to_string()),
            variant_note: snap.variant_note().map(|v| v.as_str().to_string()),
            updated_at: snap.updated_at().to_rfc3339_millis(),
        },
    }
}

/// `BottleStateTransitionOutput` を `V2BottleStateTransitionResponse` へ変換する。
pub fn to_bottle_state_response(
    out: &BottleStateTransitionOutput,
) -> V2BottleStateTransitionResponse {
    V2BottleStateTransitionResponse {
        changed: out.changed,
        commit_seq: out.commit_seq.map(|seq| seq.as_u64()),
        bottle: to_bottle_detail_response(&out.bottle),
    }
}

fn adapt_purchase_info(
    dto: V2PurchaseInfoRequest,
    http_request_id: &str,
) -> Result<PurchaseInfo, V2ApiError> {
    let purchased_on: Option<PurchaseDate> = match dto.purchased_on {
        Some(raw) => Some(PurchaseDate::from_input_str(&raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id)
                .with_field("purchase.purchased_on")
        })?),
        None => None,
    };
    let purchase_place: Option<PurchasePlace> = match dto.purchase_place {
        Some(raw) => Some(PurchasePlace::from_input(&raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id)
                .with_field("purchase.purchase_place")
        })?),
        None => None,
    };
    Ok(PurchaseInfo {
        purchased_on,
        purchase_place,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        adapt_create_honey_bottles_request, adapt_update_management_number_request,
        parse_bottle_id, MAX_CREATE_BOTTLES_QUANTITY_PER_REQUEST,
    };
    use actix_web::http::StatusCode;
    use actix_web::ResponseError;
    use common_type::v2::bottle::{
        V2CreateHoneyBottlesRequest, V2PurchaseInfoRequest, V2UpdateManagementNumberRequest,
    };
    use v2_core::domain::id::HoneyBottleId;
    use v2_core::error::ErrorCode;

    /// quantity 境界（0・1・10・11）と UUID v4・購入日時刻混入・管理番号制御文字を Presentation 層で厳格検証すること
    #[test]
    fn enforces_quantity_bounds_uuid_v4_date_format_and_management_number_at_adapter() {
        let valid_uuid: &str = "550e8400-e29b-41d4-a716-446655440000";

        // quantity == 0 -> 400 Bad Request (QUANTITY_MUST_BE_POSITIVE)
        let err_zero = adapt_create_honey_bottles_request(
            V2CreateHoneyBottlesRequest {
                request_id: valid_uuid.to_string(),
                variant_id: 1,
                quantity: 0,
                purchase: None,
            },
            "req-0",
        )
        .expect_err("quantity 0 rejected");
        assert_eq!(err_zero.status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(err_zero.to_rejection_record().error_code, ErrorCode::DtoValidationError);
        assert_eq!(err_zero.to_rejection_record().validation_code, "QUANTITY_MUST_BE_POSITIVE");
        assert_eq!(err_zero.to_rejection_record().field.as_deref(), Some("quantity"));

        // quantity == 1 および 10 -> 受理
        for ok_qty in [1_u32, MAX_CREATE_BOTTLES_QUANTITY_PER_REQUEST] {
            let cmd = adapt_create_honey_bottles_request(
                V2CreateHoneyBottlesRequest {
                    request_id: valid_uuid.to_string(),
                    variant_id: 1,
                    quantity: ok_qty,
                    purchase: None,
                },
                "req-ok",
            )
            .expect("quantity within 1..=10");
            assert_eq!(cmd.quantity().get(), ok_qty);
        }

        // quantity == 11 -> 400 Bad Request (QUANTITY_TOO_LARGE)
        let err_over = adapt_create_honey_bottles_request(
            V2CreateHoneyBottlesRequest {
                request_id: valid_uuid.to_string(),
                variant_id: 1,
                quantity: MAX_CREATE_BOTTLES_QUANTITY_PER_REQUEST + 1,
                purchase: None,
            },
            "req-11",
        )
        .expect_err("quantity 11 rejected");
        assert_eq!(err_over.status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(err_over.to_rejection_record().error_code, ErrorCode::DtoValidationError);
        assert_eq!(err_over.to_rejection_record().validation_code, "QUANTITY_TOO_LARGE");
        assert_eq!(err_over.to_rejection_record().field.as_deref(), Some("quantity"));

        // 不正 UUID（非 v4）-> 400 Bad Request
        let err_uuid = adapt_create_honey_bottles_request(
            V2CreateHoneyBottlesRequest {
                request_id: "00000000-0000-0000-0000-000000000000".to_string(),
                variant_id: 1,
                quantity: 1,
                purchase: None,
            },
            "req-uuid",
        )
        .expect_err("nil uuid rejected");
        assert_eq!(err_uuid.status_code(), StatusCode::BAD_REQUEST);

        // 購入日に時刻混入 -> 400 Bad Request
        let err_date = adapt_create_honey_bottles_request(
            V2CreateHoneyBottlesRequest {
                request_id: valid_uuid.to_string(),
                variant_id: 1,
                quantity: 1,
                purchase: Some(V2PurchaseInfoRequest {
                    purchased_on: Some("2026-12-20T00:00:00+09:00".to_string()),
                    purchase_place: None,
                }),
            },
            "req-date",
        )
        .expect_err("timestamp in purchased_on rejected");
        assert_eq!(err_date.status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(
            err_date.to_rejection_record().field.as_deref(),
            Some("purchase.purchased_on")
        );

        // 非正 bottle_id のエラーフィールド名が HTTP パス名 "bottle_id" へ変換されること
        let err_bid = parse_bottle_id(0, "req-b0").expect_err("zero bottle_id rejected");
        assert_eq!(err_bid.status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(err_bid.to_rejection_record().field.as_deref(), Some("bottle_id"));

        // 管理番号の空白のみ・改行混入 -> 400 Bad Request
        let bid: HoneyBottleId = parse_bottle_id(1, "req-b").expect("bottle id");
        assert_eq!(
            adapt_update_management_number_request(
                bid,
                V2UpdateManagementNumberRequest {
                    user_management_number: Some("   ".to_string()),
                },
                "req-m1",
            )
            .expect_err("blank management number")
            .status_code(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            adapt_update_management_number_request(
                bid,
                V2UpdateManagementNumberRequest {
                    user_management_number: Some("A\nB".to_string()),
                },
                "req-m2",
            )
            .expect_err("newline management number")
            .status_code(),
            StatusCode::BAD_REQUEST
        );
    }
}
