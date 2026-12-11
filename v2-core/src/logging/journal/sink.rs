//! 追記専用 RecoveryJournal 向けの低レベル書き込み境界（`JournalSink`）。
//!
//! 責務:
//! - Phase 3 で実装する実ファイル版 `RecoveryJournal` と、Phase 1 以降で使用する
//!   障害注入用テストダブル（`FaultJournalSink`）の共通インターフェースを定義する。
//! - `append_record` と `sync` を分離し、書込失敗・途中切断・`sync_all` 失敗・
//!   64 MiB ローテーション境界をそれぞれ独立して検証可能にする。

use crate::error::JournalError;

/// RecoveryJournal セグメントローテーションの既定上限サイズ: 64 MiB（設計仕様 §8 / §13.5）。
pub const DEFAULT_ROTATION_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024;

/// RecoveryJournal セグメントへ 1 レコード追記した結果を保持する領収メタデータ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalWriteReceipt {
    /// 追記先のアクティブセグメント名（例: `recovery-000001.open`）。
    pub segment_name: String,
    /// `segment_name` 内におけるレコード開始バイトオフセット。
    pub byte_offset: u64,
    /// 書き込まれたバイト長。
    pub bytes_written: u64,
    /// 今回の追記直前に新 `.open` セグメントへのローテーションが発生したか。
    pub rotated: bool,
}

/// UTF-8 JSON レコード単位の追記専用 Journal シンク抽象トレイト。
///
/// 実装上の制約:
/// - 並行書き込みは内部で単一 Writer として直列化すること。
/// - 単一レコードをセグメント境界で途中分割してはならない。
pub trait JournalSink: Send + Sync {
    /// アクティブな Journal セグメントへ 1 件の UTF-8 JSON ペイロードを追記する。
    fn append_record(&self, payload_utf8_json: &[u8]) -> Result<JournalWriteReceipt, JournalError>;

    /// 未同期の書き込みをディスクへ耐久同期する（`sync_all` および必要に応じた親ディレクトリ `fsync`）。
    fn sync(&self) -> Result<(), JournalError>;

    /// レコード追記と耐久同期を連続実行する。
    ///
    /// `transaction.prepared` などの必須イベントは、SQLite の `COMMIT` 前に必ずこのメソッドの成功を確認する。
    fn append_and_sync(
        &self,
        payload_utf8_json: &[u8],
    ) -> Result<JournalWriteReceipt, JournalError> {
        let receipt: JournalWriteReceipt = self.append_record(payload_utf8_json)?;
        self.sync()?;
        Ok(receipt)
    }
}
