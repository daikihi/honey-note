//! RecoveryJournal サブモジュール（`logging::journal`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod file_sink;
pub mod framing;
pub mod reader;
pub mod sink;

pub use file_sink::{
    format_finalized_segment_name, format_open_segment_name, format_unclean_segment_name,
    FileJournalSink, InMemoryDiagnosticSink, JournalDiagnosticSink, StderrDiagnosticSink,
};
pub use framing::{decode_next_frame, encode_frame, DecodedJournalFrame};
pub use reader::{JournalCorruption, JournalReadReport, JournalReader, JournalRecord};
pub use sink::{JournalSink, JournalWriteReceipt, DEFAULT_ROTATION_THRESHOLD_BYTES};
