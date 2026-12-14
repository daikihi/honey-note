//! 運用・監査イベント用 `OperationLogger`（`application.jsonl` 系統）。
//!
//! 設計仕様（§7.1 / §10）:
//! - `RecoveryJournal` とは物理ファイルを分離し、リクエスト受付・バリデーション・業務失敗・
//!   DB 失敗・トランザクション結果を含む全 13 イベントを 1 行 1 JSON（JSONL）で構造化記録する。
//! - `OperationLogger` の書き込み順には因果順序・Commit 順序を依存させない。
//! - Writer 障害時は独立診断チャネル（既定 `stderr`）へ構造化エラーを出力する。

use crate::error::{JournalError, JournalErrorKind};
use crate::logging::event::EventEnvelope;
use crate::logging::journal::file_sink::{JournalDiagnosticSink, StderrDiagnosticSink};
use serde_json::json;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

/// 運用ログ（`application.jsonl` 系統）の出力抽象トレイト。
pub trait OperationLogger: Send + Sync {
    /// 構造化イベント 1 件を記録する。
    fn record(&self, envelope: &EventEnvelope) -> Result<(), JournalError>;
}

/// 実ファイル（`application.jsonl`）へ JSONL 形式で追記する `OperationLogger` 実装。
pub struct FileOperationLogger {
    path: PathBuf,
    file: Mutex<File>,
    diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
}

impl FileOperationLogger {
    /// 指定パス（例: `logs/application.jsonl`）を Unix 権限 `0700`/`0600` で開く。
    pub fn open_default(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        Self::open_with_diagnostic(path, Arc::new(StderrDiagnosticSink))
    }

    /// 診断出力先を指定して `FileOperationLogger` を開く。
    pub fn open_with_diagnostic(
        path: impl AsRef<Path>,
        diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    ) -> Result<Self, JournalError> {
        let file_path: PathBuf = path.as_ref().to_path_buf();
        if let Some(parent) = file_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| {
                    let je: JournalError = JournalError::new(
                        JournalErrorKind::Io,
                        Some(parent.display().to_string()),
                        None,
                        format!("failed to create operation log directory: {err}"),
                    );
                    emit_op_log_diagnostic(&*diagnostic_sink, "open_dir", &je);
                    je
                })?;
                #[cfg(unix)]
                fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).map_err(|err| {
                    let je: JournalError = JournalError::new(
                        JournalErrorKind::Io,
                        Some(parent.display().to_string()),
                        None,
                        format!("failed to set operation log directory mode 0700: {err}"),
                    );
                    emit_op_log_diagnostic(&*diagnostic_sink, "chmod_dir", &je);
                    je
                })?;
            }
        }

        let mut opts: OpenOptions = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        opts.mode(0o600);

        let file: File = opts.open(&file_path).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(file_path.display().to_string()),
                None,
                format!("failed to open operation log file: {err}"),
            );
            emit_op_log_diagnostic(&*diagnostic_sink, "open_file", &je);
            je
        })?;

        #[cfg(unix)]
        fs::set_permissions(&file_path, fs::Permissions::from_mode(0o600)).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(file_path.display().to_string()),
                None,
                format!("failed to set operation log file mode 0600: {err}"),
            );
            emit_op_log_diagnostic(&*diagnostic_sink, "chmod_file", &je);
            je
        })?;

        Ok(Self {
            path: file_path,
            file: Mutex::new(file),
            diagnostic_sink,
        })
    }

    /// 出力先ファイルパスを返す。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl OperationLogger for FileOperationLogger {
    fn record(&self, envelope: &EventEnvelope) -> Result<(), JournalError> {
        let mut bytes: Vec<u8> = envelope.to_json_bytes().map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                None,
                format!("failed to serialize EventEnvelope for operation log: {err}"),
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "serialize", &je);
            je
        })?;
        bytes.push(b'\n');

        let mut guard: MutexGuard<'_, File> = self.file.lock().map_err(|_| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                None,
                "operation logger mutex poisoned",
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "lock", &je);
            je
        })?;

        guard.write_all(&bytes).and_then(|()| guard.flush()).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                None,
                format!("failed to append to operation log: {err}"),
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "write", &je);
            je
        })
    }
}

/// テスト用のインメモリ `OperationLogger` 実装。
#[derive(Debug, Default)]
pub struct InMemoryOperationLogger {
    events: Mutex<Vec<EventEnvelope>>,
}

impl InMemoryOperationLogger {
    /// 空のインメモリ運用ロガーを生成する。
    pub fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
        }
    }

    /// 記録された全イベントのスナップショットを返す。
    pub fn snapshot(&self) -> Vec<EventEnvelope> {
        let guard: MutexGuard<'_, Vec<EventEnvelope>> = self
            .events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clone()
    }
}

impl OperationLogger for InMemoryOperationLogger {
    fn record(&self, envelope: &EventEnvelope) -> Result<(), JournalError> {
        let mut guard: MutexGuard<'_, Vec<EventEnvelope>> = self
            .events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(envelope.clone());
        Ok(())
    }
}

fn emit_op_log_diagnostic(sink: &dyn JournalDiagnosticSink, stage: &str, err: &JournalError) {
    let payload: serde_json::Value = json!({
        "diagnostic": "operation_logger_writer_error",
        "stage": stage,
        "kind": err.kind,
        "path": err.segment_name,
        "message": err.message,
    });
    sink.emit_diagnostic_line(&payload.to_string());
}

#[cfg(test)]
mod tests {
    use super::{FileOperationLogger, InMemoryOperationLogger, OperationLogger};
    use crate::clock::JstDateTime;
    use crate::logging::context::LogContext;
    use crate::logging::event::{EventEnvelope, LogEvent, OperationStartedPayload};
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    /// FileOperationLogger が Unix 0700/0600 権限を強制し、再オープン後も既存行を切り捨てず末尾追記できること
    #[test]
    fn file_operation_logger_appends_valid_jsonl_lines() {
        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let log_dir: PathBuf = temp_dir.path().join("logs");
        let log_path: PathBuf = log_dir.join("application.jsonl");

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 10, 15, 0, 0).unwrap();
        let env1: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty().with_http_request_id("http-1"),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "TestOp1".to_string(),
            }),
        );
        let env2: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty().with_http_request_id("http-2"),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "TestOp2".to_string(),
            }),
        );

        {
            let logger: FileOperationLogger =
                FileOperationLogger::open_default(&log_path).expect("open operation logger");

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let dir_mode: u32 = fs::metadata(&log_dir).unwrap().permissions().mode() & 0o777;
                let file_mode: u32 = fs::metadata(&log_path).unwrap().permissions().mode() & 0o777;
                assert_eq!(dir_mode, 0o700, "operation log dir must be 0700");
                assert_eq!(file_mode, 0o600, "operation log file must be 0600");
            }

            logger.record(&env1).expect("record first event");
        }

        // クローズ後に再オープンして追記しても 1 行目が消えず 2 行になること。
        {
            let reopened: FileOperationLogger =
                FileOperationLogger::open_default(&log_path).expect("reopen operation logger");
            reopened.record(&env2).expect("record second event");
        }

        let content: String = fs::read_to_string(&log_path).expect("read application.jsonl");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        let decoded1: EventEnvelope = serde_json::from_str(lines[0]).expect("parse line 1");
        let decoded2: EventEnvelope = serde_json::from_str(lines[1]).expect("parse line 2");
        assert_eq!(decoded1, env1);
        assert_eq!(decoded2, env2);
    }

    /// InMemoryOperationLogger がイベント順序を保持してスナップショット返却できること
    #[test]
    fn in_memory_operation_logger_captures_events_in_order() {
        let logger: InMemoryOperationLogger = InMemoryOperationLogger::new();
        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 10, 15, 0, 0).unwrap();
        let env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "MemOp".to_string(),
            }),
        );
        logger.record(&env).expect("record");
        assert_eq!(logger.snapshot(), vec![env]);
    }
}
