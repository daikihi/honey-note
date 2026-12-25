//! HoneyNote v2 Bottle コントローラ（`/honey-note/api/v2/bottles*`）。
//!
//! エンドポイント:
//! - `POST  /honey-note/api/v2/bottles`（`CreateHoneyBottles`：新規 `201 Created` / リプレイ `200 OK`）
//! - `GET   /honey-note/api/v2/bottles`
//! - `GET   /honey-note/api/v2/bottles/{bottle_id}`
//! - `PATCH /honey-note/api/v2/bottles/{bottle_id}/management-number`
//! - `POST  /honey-note/api/v2/bottles/{bottle_id}/archive`
//! - `POST  /honey-note/api/v2/bottles/{bottle_id}/restore`

use crate::v2::auth::AuthenticatedV2User;
use crate::v2::error::V2ApiError;
use crate::v2::extractors::StrictJson;
use crate::v2::middleware::HttpRequestContext;
use crate::v2::request_adapters::{
    adapt_create_honey_bottles_request, adapt_update_management_number_request, parse_bottle_id,
    to_bottle_detail_response, to_bottle_state_response, to_create_bottles_response,
};
use crate::v2::state::V2AppState;
use actix_web::{get, patch, post, web, HttpRequest, HttpResponse};
use common_type::v2::bottle::{
    V2BottleDetailResponse, V2BottleListResponse, V2BottleStateTransitionResponse,
    V2CreateHoneyBottlesRequest, V2CreateHoneyBottlesResponse, V2UpdateManagementNumberRequest,
};
use std::sync::Arc;
use v2_core::domain::command::{
    ArchiveBottleCommand, CreateHoneyBottlesCommand, RestoreBottleCommand,
    UpdateBottleManagementNumberCommand,
};
use v2_core::domain::entity::HoneyBottle;
use v2_core::domain::id::HoneyBottleId;
use v2_core::logging::LogContext;
use v2_core::use_case::{
    execute_archive_bottle, execute_create_honey_bottles, execute_restore_bottle,
    execute_update_bottle_management_number, get_owned_bottle, list_owned_bottles,
    BottleStateTransitionOutput, CreateHoneyBottlesOutput,
};

/// 物理ボトル作成（`POST /honey-note/api/v2/bottles`）。
#[post("/bottles")]
pub async fn create_bottles(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    payload: StrictJson<V2CreateHoneyBottlesRequest>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let command: CreateHoneyBottlesCommand =
        adapt_create_honey_bottles_request(payload.into_inner(), &http_request_id)
            .map_err(|err| err.with_actor_user_id(user.user_id()))?;

    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id())
        .with_request_id(command.request_id());

    let output: CreateHoneyBottlesOutput = execute_create_honey_bottles(
        Arc::clone(state.transaction_manager()),
        user.user_id(),
        context,
        command,
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2CreateHoneyBottlesResponse = to_create_bottles_response(&output);
    if output.replayed {
        Ok(HttpResponse::Ok().json(body))
    } else {
        Ok(HttpResponse::Created().json(body))
    }
}

/// ログイン中ユーザーのボトル一覧取得（`GET /honey-note/api/v2/bottles`）。
#[get("/bottles")]
pub async fn list_bottles(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let bottles: Vec<HoneyBottle> = list_owned_bottles(state.transaction_manager(), user.user_id())
        .await
        .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2BottleListResponse = V2BottleListResponse {
        bottles: bottles.iter().map(to_bottle_detail_response).collect(),
    };
    Ok(HttpResponse::Ok().json(body))
}

/// ボトル詳細取得（`GET /honey-note/api/v2/bottles/{bottle_id}`）。
#[get("/bottles/{bottle_id}")]
pub async fn get_bottle(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let bottle_id: HoneyBottleId = parse_bottle_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());

    let bottle: HoneyBottle =
        get_owned_bottle(state.transaction_manager(), user.user_id(), context, bottle_id)
            .await
            .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2BottleDetailResponse = to_bottle_detail_response(&bottle);
    Ok(HttpResponse::Ok().json(body))
}

/// ボトルの任意管理番号更新（`PATCH /honey-note/api/v2/bottles/{bottle_id}/management-number`）。
#[patch("/bottles/{bottle_id}/management-number")]
pub async fn update_management_number(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
    payload: StrictJson<V2UpdateManagementNumberRequest>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let bottle_id: HoneyBottleId = parse_bottle_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let command: UpdateBottleManagementNumberCommand =
        adapt_update_management_number_request(bottle_id, payload.into_inner(), &http_request_id)
            .map_err(|err| err.with_actor_user_id(user.user_id()))?;

    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());

    let output: BottleStateTransitionOutput = execute_update_bottle_management_number(
        Arc::clone(state.transaction_manager()),
        user.user_id(),
        context,
        command,
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2BottleStateTransitionResponse = to_bottle_state_response(&output);
    Ok(HttpResponse::Ok().json(body))
}

/// ボトルアーカイブ（`POST /honey-note/api/v2/bottles/{bottle_id}/archive`）。
#[post("/bottles/{bottle_id}/archive")]
pub async fn archive_bottle(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let bottle_id: HoneyBottleId = parse_bottle_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());

    let output: BottleStateTransitionOutput = execute_archive_bottle(
        Arc::clone(state.transaction_manager()),
        user.user_id(),
        context,
        ArchiveBottleCommand::new(bottle_id),
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2BottleStateTransitionResponse = to_bottle_state_response(&output);
    Ok(HttpResponse::Ok().json(body))
}

/// ボトル復元（`POST /honey-note/api/v2/bottles/{bottle_id}/restore`）。
#[post("/bottles/{bottle_id}/restore")]
pub async fn restore_bottle(
    req: HttpRequest,
    state: web::Data<V2AppState>,
    user: AuthenticatedV2User,
    path: web::Path<i64>,
) -> Result<HttpResponse, V2ApiError> {
    let http_request_id: String = HttpRequestContext::id_from_request(&req);
    let bottle_id: HoneyBottleId = parse_bottle_id(path.into_inner(), &http_request_id)
        .map_err(|err| err.with_actor_user_id(user.user_id()))?;
    let context: LogContext = LogContext::empty()
        .with_http_request_id(&http_request_id)
        .with_actor_user_id(user.user_id());

    let output: BottleStateTransitionOutput = execute_restore_bottle(
        Arc::clone(state.transaction_manager()),
        user.user_id(),
        context,
        RestoreBottleCommand::new(bottle_id),
    )
    .await
    .map_err(|err| V2ApiError::from_core_error(err, user.user_id(), &http_request_id))?;

    let body: V2BottleStateTransitionResponse = to_bottle_state_response(&output);
    Ok(HttpResponse::Ok().json(body))
}
