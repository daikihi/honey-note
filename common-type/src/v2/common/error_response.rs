//! HoneyNote v2 共通 HTTP エラーレスポンス DTO。
//!
//! 責務:
//! - すべての v2 API エラー応答で一貫した JSON 構造（WASM 互換）を提供する。
//! - `message` には内部スタックトレース・Cookie・パスワード等の機密情報を一切含めない。

use serde::{Deserialize, Serialize};

/// HoneyNote v2 の共通エラーレスポンス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2ErrorResponse {
    /// 共通エラー大分類（例: `"DTO_VALIDATION_ERROR"`, `"AUTHENTICATION_ERROR"`）。
    pub error_code: String,
    /// 機械判別可能な詳細コード（例: `"UNKNOWN_FIELD"`, `"PAYLOAD_TOO_LARGE"`, `"USER_EXPIRED"`）。
    pub validation_code: String,
    /// クライアント向けの安全なエラーメッセージ。
    pub message: String,
    /// エラー対象フィールド名（リクエスト全体エラーの場合は `None`）。
    pub field: Option<String>,
    /// HTTP 試行ごとに発行された追跡 ID（`X-Request-Id` および `application.jsonl` と一致）。
    pub http_request_id: String,
}
