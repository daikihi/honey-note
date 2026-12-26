//! Product / Variant 向け Presentation 層 `RequestAdapter` およびレスポンス変換。
//!
//! 責務（3 層バリデーション原則）:
//! - パスパラメータ・HTTP DTO を検証済みの Domain ID / VO / Command へ変換する。
//! - 変換失敗時は生の入力値を返さず安全な `400 Bad Request`（`DTO_VALIDATION_ERROR`）を返す。

use crate::v2::error::V2ApiError;
use common_type::v2::product::{
    V2CreateProductRequest, V2CreateVariantRequest, V2ProductResponse, V2VariantResponse,
};
use v2_core::domain::command::{CreateProductCommand, CreateVariantCommand};
use v2_core::domain::entity::{HoneyProduct, HoneyProductVariant};
use v2_core::domain::id::{BeekeeperId, FlowerId, ProductId};
use v2_core::domain::values::{
    BottleMemoBody, HarvestYear, HoneyProductName, PositiveGrams, SingleLineText, VariantLabel,
};

/// パスパラメータ `product_id` を検証して `ProductId` へ変換する。
pub fn parse_product_id(raw: i64, http_request_id: &str) -> Result<ProductId, V2ApiError> {
    ProductId::new(raw).map_err(|err| {
        V2ApiError::from_adapter_validation(err, http_request_id).with_field("product_id")
    })
}

/// `V2CreateProductRequest` を検証済み `CreateProductCommand` へ変換する。
pub fn adapt_create_product_request(
    dto: V2CreateProductRequest,
    http_request_id: &str,
) -> Result<CreateProductCommand, V2ApiError> {
    let name_jp: HoneyProductName = HoneyProductName::from_input(&dto.name_jp)
        .map_err(|err| V2ApiError::from_adapter_validation(err, http_request_id).with_field("name_jp"))?;

    let name_en: Option<HoneyProductName> = match dto.name_en {
        Some(raw) => Some(
            HoneyProductName::from_input(&raw).map_err(|err| {
                V2ApiError::from_adapter_validation(err, http_request_id).with_field("name_en")
            })?,
        ),
        None => None,
    };

    let beekeeper_id: Option<BeekeeperId> = match dto.beekeeper_id {
        Some(raw) => Some(BeekeeperId::new(raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("beekeeper_id")
        })?),
        None => None,
    };

    let honey_type: Option<SingleLineText> =
        parse_opt_single_line(dto.honey_type, "honey_type", http_request_id)?;
    let origin_country: Option<SingleLineText> =
        parse_opt_single_line(dto.origin_country, "origin_country", http_request_id)?;
    let origin_region: Option<SingleLineText> =
        parse_opt_single_line(dto.origin_region, "origin_region", http_request_id)?;
    let origin_city: Option<SingleLineText> =
        parse_opt_single_line(dto.origin_city, "origin_city", http_request_id)?;

    let mut flower_ids: Vec<FlowerId> = Vec::with_capacity(dto.flower_ids.len());
    for raw_flower_id in dto.flower_ids {
        let flower_id: FlowerId = FlowerId::new(raw_flower_id).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("flower_ids")
        })?;
        flower_ids.push(flower_id);
    }

    let note: Option<BottleMemoBody> = match dto.note {
        Some(raw) => Some(BottleMemoBody::from_input(&raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("note")
        })?),
        None => None,
    };

    Ok(CreateProductCommand::new(
        name_jp,
        name_en,
        beekeeper_id,
        honey_type,
        origin_country,
        origin_region,
        origin_city,
        flower_ids,
        note,
    ))
}

/// `V2CreateVariantRequest` を検証済み `CreateVariantCommand` へ変換する。
pub fn adapt_create_variant_request(
    product_id: ProductId,
    dto: V2CreateVariantRequest,
    http_request_id: &str,
) -> Result<CreateVariantCommand, V2ApiError> {
    let variant_label: Option<VariantLabel> = match dto.variant_label {
        Some(raw) => Some(VariantLabel::from_input(&raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("variant_label")
        })?),
        None => None,
    };

    let harvest_year: Option<HarvestYear> = match dto.harvest_year {
        Some(raw) => Some(HarvestYear::new(raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("harvest_year")
        })?),
        None => None,
    };

    let volume_grams: Option<PositiveGrams> = match dto.volume_grams {
        Some(raw) => Some(PositiveGrams::new(raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("volume_grams")
        })?),
        None => None,
    };

    let note: Option<BottleMemoBody> = match dto.note {
        Some(raw) => Some(BottleMemoBody::from_input(&raw).map_err(|err| {
            V2ApiError::from_adapter_validation(err, http_request_id).with_field("note")
        })?),
        None => None,
    };

    Ok(CreateVariantCommand::new(
        product_id,
        variant_label,
        harvest_year,
        volume_grams,
        note,
    ))
}

/// `HoneyProduct` を `V2ProductResponse` DTO へ変換する。
pub fn to_product_response(product: &HoneyProduct) -> V2ProductResponse {
    V2ProductResponse {
        id: product.id().as_i64(),
        name_jp: product.name_jp().as_str().to_string(),
        name_en: product.name_en().map(|v| v.as_str().to_string()),
        beekeeper_id: product.beekeeper_id().map(|v| v.as_i64()),
        honey_type: product.honey_type().map(|v| v.as_str().to_string()),
        origin_country: product.origin_country().map(|v| v.as_str().to_string()),
        origin_region: product.origin_region().map(|v| v.as_str().to_string()),
        origin_city: product.origin_city().map(|v| v.as_str().to_string()),
        flower_ids: product.flower_ids().iter().map(|id| id.as_i64()).collect(),
        note: product.note().map(|v| v.as_str().to_string()),
        created_at: product.created_at().to_rfc3339_millis(),
        updated_at: product.updated_at().to_rfc3339_millis(),
    }
}

/// `HoneyProductVariant` を `V2VariantResponse` DTO へ変換する。
pub fn to_variant_response(variant: &HoneyProductVariant) -> V2VariantResponse {
    V2VariantResponse {
        id: variant.id().as_i64(),
        product_id: variant.product_id().as_i64(),
        variant_label: variant.variant_label().map(|v| v.as_str().to_string()),
        harvest_year: variant.harvest_year().map(|v| v.as_u16()),
        volume_grams: variant.volume_grams().map(|v| v.as_u32()),
        note: variant.note().map(|v| v.as_str().to_string()),
        created_at: variant.created_at().to_rfc3339_millis(),
        updated_at: variant.updated_at().to_rfc3339_millis(),
    }
}

fn parse_opt_single_line(
    raw: Option<String>,
    field: &'static str,
    http_request_id: &str,
) -> Result<Option<SingleLineText>, V2ApiError> {
    match raw {
        Some(value) => SingleLineText::from_input(field, &value)
            .map(Some)
            .map_err(|err| {
                V2ApiError::from_adapter_validation(err, http_request_id).with_field(field)
            }),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::{adapt_create_product_request, adapt_create_variant_request, parse_product_id};
    use actix_web::http::StatusCode;
    use actix_web::ResponseError;
    use common_type::v2::product::{V2CreateProductRequest, V2CreateVariantRequest};
    use v2_core::domain::id::ProductId;

    /// Product / Variant RequestAdapter が正常入力を正規化変換し、不正 ID・空白名・範囲外数値を 400 Bad Request で拒否すること
    #[test]
    fn adapts_valid_product_and_variant_and_rejects_invalid_fields() {
        let err_pid = parse_product_id(0, "req-1").expect_err("zero id");
        assert_eq!(err_pid.status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(err_pid.to_rejection_record().field.as_deref(), Some("product_id"));
        let pid: ProductId = parse_product_id(10, "req-1").expect("valid product id");

        let valid_prod = adapt_create_product_request(
            V2CreateProductRequest {
                name_jp: "  信州アカシア  ".to_string(),
                name_en: None,
                beekeeper_id: None,
                honey_type: Some(" 単花蜜 ".to_string()),
                origin_country: None,
                origin_region: None,
                origin_city: Some(" 松本市 ".to_string()),
                flower_ids: vec![5, 2, 5],
                note: None,
            },
            "req-1",
        )
        .expect("valid product");
        assert_eq!(valid_prod.name_jp().as_str(), "信州アカシア");
        assert_eq!(valid_prod.flower_ids().len(), 2);

        let blank_name = adapt_create_product_request(
            V2CreateProductRequest {
                name_jp: "   ".to_string(),
                name_en: None,
                beekeeper_id: None,
                honey_type: None,
                origin_country: None,
                origin_region: None,
                origin_city: None,
                flower_ids: Vec::new(),
                note: None,
            },
            "req-2",
        )
        .expect_err("blank name");
        assert_eq!(blank_name.status_code(), StatusCode::BAD_REQUEST);

        let zero_grams = adapt_create_variant_request(
            pid,
            V2CreateVariantRequest {
                variant_label: None,
                harvest_year: Some(2026),
                volume_grams: Some(0),
                note: None,
            },
            "req-3",
        )
        .expect_err("zero grams");
        assert_eq!(zero_grams.status_code(), StatusCode::BAD_REQUEST);

        let zero_year = adapt_create_variant_request(
            pid,
            V2CreateVariantRequest {
                variant_label: None,
                harvest_year: Some(0),
                volume_grams: Some(300),
                note: None,
            },
            "req-4",
        )
        .expect_err("zero year");
        assert_eq!(zero_year.status_code(), StatusCode::BAD_REQUEST);
    }
}
