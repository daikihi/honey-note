//! RecoveryJournal サブモジュール（`logging::journal`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod sink;

pub use sink::{JournalSink, JournalWriteReceipt, DEFAULT_ROTATION_THRESHOLD_BYTES};
