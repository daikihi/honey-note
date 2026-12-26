//! 業務状態・既存データ競合エラー（`ConflictError`）。
//!
//! 責務:
//! - 入力形式自体は妥当だが、現在の DB 状態や既存レコードと競合して実行できない状態を表す
//!   （冪等性キー競合・ユーザー内管理番号重複・`Archived` ボトル編集拒否など）。
//! - DB の制約名・テーブル名・他リクエストのハッシュなど内部詳細は含めず、
//!   機械判別可能な `code` と安全な固定メッセージのみを保持する。

use thiserror::Error;

/// 既存データ・ライフサイクル状態との競合を表すエラー（HTTP `409 Conflict` 相当）。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("conflict ({code}): {message}")]
pub struct ConflictError {
    /// 機械判別可能な競合コード（例: `"IDEMPOTENCY_CONFLICT"`, `"DUPLICATE_USER_MANAGEMENT_NUMBER"`, `"ARCHIVED_BOTTLE_IMMUTABLE"`）。
    pub code: String,
    /// 関連フィールド名（任意）。
    pub field: Option<String>,
    /// 内部詳細を含まない安全な説明メッセージ。
    pub message: String,
}

impl ConflictError {
    /// フィールド指定なしの `ConflictError` を生成する。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            field: None,
            message: message.into(),
        }
    }

    /// 対象フィールド名を付与する。
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }
}
