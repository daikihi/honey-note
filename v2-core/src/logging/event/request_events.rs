//! HTTP リクエスト入口イベント（`request.received` / `request.rejected`）の Payload 定義。
//!
//! セキュリティ原則（設計仕様 §10）:
//! - Authorization ヘッダ、Cookie、セッショントークン、パスワード等の機密情報は
//!   Payload フィールドとして一切保持しない。

use crate::error::ErrorCode;
use serde::{Deserialize, Serialize};

/// `request.received` イベントの Payload（DTO 解析前の受付記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestReceivedPayload {
    /// HTTP メソッド（例: `"POST"`, `"GET"`）。
    pub method: String,
    /// 機密クエリを含まないリクエストパス（例: `"/api/v2/honey-bottles"`）。
    pub path: String,
    /// クライアント接続元アドレス（取得可能な場合のみ）。
    pub remote_addr: Option<String>,
}

/// `request.rejected` イベントの Payload（DTO 検証失敗・不正リクエスト拒否記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestRejectedPayload {
    /// 共通エラー大分類（例: `ErrorCode::DtoValidationError`）。
    pub error_code: ErrorCode,
    /// 拒否対象フィールド名（リクエスト全体エラーの場合は `None`）。
    pub field: Option<String>,
    /// 機械判別可能なバリデーションコード（例: `"OUT_OF_RANGE"`）。
    pub validation_code: String,
    /// 人間向けの拒否理由。
    pub reason: String,
}
