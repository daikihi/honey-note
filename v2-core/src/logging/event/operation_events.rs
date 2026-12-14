//! 業務操作（UseCase）ライフサイクルイベントの Payload 定義。
//!
//! 対象イベント:
//! - `operation.started`
//! - `operation.accepted`（正規化済み Command の耐久記録：方式 3B）
//! - `operation.completed`
//! - `operation.failed`
//! - `operation.replayed`

use crate::domain::id::CommitSeq;
use crate::error::{ErrorCode, TransactionOutcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `operation.started` イベントの Payload（UseCase 開始記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationStartedPayload {
    /// 実行する業務操作名（例: `"CreateHoneyBottles"`）。
    pub operation_name: String,
}

/// `operation.accepted` イベントの Payload（検証・正規化済み Command の記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationAcceptedPayload {
    /// 実行する業務操作名。
    pub operation_name: String,
    /// 冪等性フィンガープリント計算仕様バージョン（該当操作のみ `Some`）。
    pub fingerprint_version: Option<u32>,
    /// 正規化済み Command の SHA-256 フィンガープリント（該当操作のみ `Some`）。
    pub command_fingerprint: Option<String>,
    /// 復旧・監査に有用な正規化済み Command 全体（パスワード等の秘密情報は除外済みであること）。
    pub normalized_command: Value,
}

/// `operation.completed` イベントの Payload（UseCase 最終成功記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationCompletedPayload {
    /// 完了した業務操作名。
    pub operation_name: String,
    /// 書き込み確定時の論理クロック（無変更 No-op 時は `None`）。
    pub commit_seq: Option<CommitSeq>,
    /// トランザクション最終観測結果（例: `Committed` / `NotStarted`）。
    pub outcome: TransactionOutcome,
    /// 作成・更新された主エンティティ ID 一覧。
    pub result_ids: Vec<i64>,
}

/// `operation.failed` イベントの Payload（UseCase 最終失敗記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationFailedPayload {
    /// 失敗した業務操作名。
    pub operation_name: String,
    /// 失敗原因の共通エラー分類。
    pub error_code: ErrorCode,
    /// 原因とは独立したトランザクション最終観測結果。
    pub outcome: TransactionOutcome,
    /// 人間向けの失敗詳細メッセージ。
    pub reason: String,
}

/// `operation.replayed` イベントの Payload（成功済み冪等リクエストの再利用記録）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationReplayedPayload {
    /// リプレイされた業務操作名。
    pub operation_name: String,
    /// 初回成功時に確定した論理クロック。
    pub original_commit_seq: CommitSeq,
    /// 返却した保存済みレスポンスの参照情報（任意）。
    pub result_reference: Option<String>,
}
