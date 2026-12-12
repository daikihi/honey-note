//! RecoveryJournal の永続化・同期・ローテーション・破損検出に関するエラー型（`JournalError`）。

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// RecoveryJournal 失敗種別の分類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalErrorKind {
    /// アクティブセグメントへのレコード追記に失敗。
    WriteFailed,
    /// `sync_all` や親ディレクトリ `fsync` による耐久同期に失敗。
    SyncFailed,
    /// `.open` から `.jsonl` へのセグメントローテーションに失敗。
    RotationFailed,
    /// 末尾途中切断・フレームヘッダ不正・チェックサム不一致などの破損を検出。
    CorruptionDetected,
    /// その他のファイルシステム／I/O 障害。
    Io,
}

/// `JournalSink` または Journal リーダから返却されるエラー。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("journal error ({kind:?}): {message}")]
pub struct JournalError {
    pub kind: JournalErrorKind,
    /// 対象セグメントファイル名またはパス（特定できない場合は `None`）。
    pub segment_name: Option<String>,
    /// セグメント内の開始バイトオフセット（該当しない場合は `None`）。
    pub byte_offset: Option<u64>,
    pub message: String,
}

impl JournalError {
    /// 任意のセグメント位置情報付きで `JournalError` を生成する。
    pub fn new(
        kind: JournalErrorKind,
        segment_name: Option<String>,
        byte_offset: Option<u64>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            segment_name,
            byte_offset,
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{JournalError, JournalErrorKind};

    /// JournalError がセグメント名・バイトオフセット・障害種別を保持すること
    #[test]
    fn preserves_segment_and_offset_metadata() {
        let err: JournalError = JournalError::new(
            JournalErrorKind::SyncFailed,
            Some("recovery-000001.open".to_string()),
            Some(4096),
            "simulated fsync failure",
        );
        assert_eq!(err.kind, JournalErrorKind::SyncFailed);
        assert_eq!(err.segment_name.as_deref(), Some("recovery-000001.open"));
        assert_eq!(err.byte_offset, Some(4096));
    }
}
