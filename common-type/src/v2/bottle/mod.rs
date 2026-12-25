//! Bottle DTO モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う。

pub mod bottle_detail_response;
pub mod bottle_snapshot_response;
pub mod bottle_state_response;
pub mod create_bottles_request;
pub mod create_bottles_response;
pub mod purchase_info_dto;
pub mod update_management_number_request;

pub use bottle_detail_response::{V2BottleDetailResponse, V2BottleListResponse};
pub use bottle_snapshot_response::V2BottleProductSnapshotResponse;
pub use bottle_state_response::V2BottleStateTransitionResponse;
pub use create_bottles_request::V2CreateHoneyBottlesRequest;
pub use create_bottles_response::{V2CreateHoneyBottlesResponse, V2CreatedBottleItem};
pub use purchase_info_dto::{V2PurchaseInfoRequest, V2PurchaseInfoResponse};
pub use update_management_number_request::V2UpdateManagementNumberRequest;
