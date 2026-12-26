//! HoneyNote v2 Product / Variant コントローラ（`/honey-note/api/v2/products*`）。
//!
//! エンドポイント:
//! - `POST /honey-note/api/v2/products`
//! - `GET  /honey-note/api/v2/products`
//! - `GET  /honey-note/api/v2/products/{product_id}`
//! - `POST /honey-note/api/v2/products/{product_id}/variants`
//! - `GET  /honey-note/api/v2/products/{product_id}/variants`

use crate::v2::auth::AuthenticatedV2User;
use crate::v2::error::V2ApiError;
use crate::v2::extractors::StrictJson;
use crate::v2::middleware::HttpRequestContext;
use crate::v2::request_adapters::{
    adapt_create_product_request, adapt_create_variant_request, parse_product_id,
    to_product_response, to_variant_response,
};
use crate::v2::state::V2AppState;
use actix_web::{get, post, web, HttpRequest, HttpResponse};
use common_type::v2::product::{
    V2CreateProductRequest, V2CreateVariantRequest, V2ProductListResponse, V2ProductResponse,
    V2VariantListResponse, V2VariantResponse,
};
use std::sync::Arc;
use v2_core::domain::command::{CreateProductCommand, CreateVariantCommand};
use v2_core::domain::entity::{HoneyProduct, HoneyProductVariant};
use v2_core::domain::id::ProductId;
use v2_core::logging::LogContext;
use v2_core::use_case::{
    execute_create_product, execute_create_variant, get_owned_product, list_owned_products,
    list_owned_variants_for_product, CreateProductOutput, CreateVariantOutput,
};

/// 商品マスター新規作成（`POST /honey-note/api/v2/products`）。
#[post("/products")]
pub async fn create_product(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    payload: StrictJson<V2CreateProductRequest>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let command: CreateProductCommand =
        adapt_create_product_request(payload.into_inner(), &http_request_id)
            .map_err(|err| err.with_actor_user_id(user.user_id()))?;

    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());
    let output: CreateProductOutput = execute_create_product(
        Arc::clone(state.transaction_manager()),
        user.user_id(),
        context,
        command,
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2ProductResponse = to_product_response(&output.product);
    Ok(HttpResponse::Created().json(body))
}

/// ログイン中ユーザーの商品一覧取得（`GET /honey-note/api/v2/products`）。
#[get("/products")]
pub async fn list_products(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let products: Vec<HoneyProduct> =
        list_owned_products(state.transaction_manager(), user.user_id())
            .await
            .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2ProductListResponse = V2ProductListResponse {
        products: products.iter().map(to_product_response).collect(),
    };
    Ok(HttpResponse::Ok().json(body))
}

/// 商品詳細取得（`GET /honey-note/api/v2/products/{product_id}`）。
#[get("/products/{product_id}")]
pub async fn get_product(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let product_id: ProductId = parse_product_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());

    let product: HoneyProduct =
        get_owned_product(state.transaction_manager(), user.user_id(), context, product_id)
            .await
            .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2ProductResponse = to_product_response(&product);
    Ok(HttpResponse::Ok().json(body))
}

/// 商品バリエーション新規作成（`POST /honey-note/api/v2/products/{product_id}/variants`）。
#[post("/products/{product_id}/variants")]
pub async fn create_variant(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
    payload: StrictJson<V2CreateVariantRequest>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let product_id: ProductId = parse_product_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let command: CreateVariantCommand =
        adapt_create_variant_request(product_id, payload.into_inner(), &http_request_id)
            .map_err(|err| err.with_actor_user_id(user.user_id()))?;

    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());
    let output: CreateVariantOutput = execute_create_variant(
        Arc::clone(state.transaction_manager()),
        user.user_id(),
        context,
        command,
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2VariantResponse = to_variant_response(&output.variant);
    Ok(HttpResponse::Created().json(body))
}

/// 商品バリエーション一覧取得（`GET /honey-note/api/v2/products/{product_id}/variants`）。
#[get("/products/{product_id}/variants")]
pub async fn list_variants(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let product_id: ProductId = parse_product_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());

    let variants: Vec<HoneyProductVariant> = list_owned_variants_for_product(
        state.transaction_manager(),
        user.user_id(),
        context,
        product_id,
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2VariantListResponse = V2VariantListResponse {
        variants: variants.iter().map(to_variant_response).collect(),
    };
    Ok(HttpResponse::Ok().json(body))
}
