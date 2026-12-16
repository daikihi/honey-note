//! 運用・監査イベント用 `OperationLogger`（`application.jsonl` 系統）。
//!
//! 設計仕様（§7.1 / §10）:
//! - `RecoveryJournal` とは物理ファイルを分離し、リクエスト受付・バリデーション・業務失敗・
//!   DB 失敗・トランザクション結果を含む全 13 イベントを 1 行 1 JSON（JSONL）で構造化記録する。
//! - 出力時には `EventEnvelope::redacted_for_operation_log()` を強制適用し、
//!   `password_hash` 等の機密項目が `application.jsonl` へ残ることを構造的に防ぐ。
//! - 既存の共有親ディレクトリ（例: `.`）のパーミッションは変更せず、ロガーが新規作成した
//!   ディレクトリのみ Unix `0700`、ログファイルは `0600` を設定する。
//! - 部分書込失敗時は排他ロック保持のまま開始位置へ `set_len` ロールバックし、
//!   巻き戻しにも失敗した場合は修復まで以降の追記を拒否する。

use crate::error::{JournalError, JournalErrorKind};
use crate::logging::event::EventEnvelope;
use crate::logging::journal::file_sink::{JournalDiagnosticSink, StderrDiagnosticSink};
use serde_json::json;
use std::collections::HashSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

/// 同一プロセス内での二重オープンを防ぐアクティブ運用ログファイル集合。
static ACTIVE_OP_LOG_FILES: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn active_op_log_files() -> &'static Mutex<HashSet<PathBuf>> {
    ACTIVE_OP_LOG_FILES.get_or_init(|| Mutex::new(HashSet::new()))
}

struct OpLogProcessLockGuard {
    canonical_path: PathBuf,
}

impl Drop for OpLogProcessLockGuard {
    fn drop(&mut self) {
        let mut files: MutexGuard<'_, HashSet<PathBuf>> = active_op_log_files()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        files.remove(&self.canonical_path);
    }
}

/// 運用ログ（`application.jsonl` 系統）の出力抽象トレイト。
pub trait OperationLogger: Send + Sync {
    /// 構造化イベント 1 件を記録する（機密項目は強制マスクされる）。
    fn record(&self, envelope: &EventEnvelope) -> Result<(), JournalError>;
}

struct FileLoggerState {
    file: File,
    tainted_reason: Option<String>,
}

/// 実ファイル（`application.jsonl`）へ JSONL 形式で追記する `OperationLogger` 実装。
pub struct FileOperationLogger {
    path: PathBuf,
    _process_lock: OpLogProcessLockGuard,
    state: Mutex<FileLoggerState>,
    diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    #[cfg(test)]
    inject_partial_write_once: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    inject_rollback_fail_once: std::sync::atomic::AtomicBool,
}

impl FileOperationLogger {
    /// 指定パス（例: `logs/application.jsonl`）を開く。
    /// ロガー自身が新規作成したディレクトリのみ Unix `0700`、ファイルは `0600` を設定する。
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
            if !parent.as_os_str().is_empty() && !parent.exists() {
                create_missing_dirs_with_mode_0700(parent, &*diagnostic_sink)?;
            }
        }

        let mut opts: OpenOptions = OpenOptions::new();
        opts.create(true).read(true).write(true);
        #[cfg(unix)]
        opts.mode(0o600);

        let mut file: File = opts.open(&file_path).map_err(|err| {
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

        // 1. 同一プロセス内および他プロセスからの二重オープンを排他ロックで拒否する（#10）。
        let canonical_path: PathBuf = fs::canonicalize(&file_path).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(file_path.display().to_string()),
                None,
                format!("failed to canonicalize operation log path: {err}"),
            );
            emit_op_log_diagnostic(&*diagnostic_sink, "canonicalize_file", &je);
            je
        })?;
        {
            let mut files: MutexGuard<'_, HashSet<PathBuf>> = active_op_log_files()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if files.contains(&canonical_path) {
                let je: JournalError = JournalError::new(
                    JournalErrorKind::Io,
                    Some(canonical_path.display().to_string()),
                    None,
                    "operation log file is already open by another FileOperationLogger in this process",
                );
                emit_op_log_diagnostic(&*diagnostic_sink, "lock_file_in_process", &je);
                return Err(je);
            }
            files.insert(canonical_path.clone());
        }
        let process_lock: OpLogProcessLockGuard = OpLogProcessLockGuard { canonical_path };

        if let Err(err) = file.try_lock() {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(file_path.display().to_string()),
                None,
                format!("operation log file is already locked by another writer process: {err}"),
            );
            emit_op_log_diagnostic(&*diagnostic_sink, "try_lock_file", &je);
            return Err(je);
        }

        // 2. 再オープン時に前回の部分書込断片（改行欠落や不正 JSON 末尾行）が残っていないか検証する（#10）。
        validate_existing_operation_log_tail(&mut file, &file_path, &*diagnostic_sink)?;

        file.seek(SeekFrom::End(0)).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(file_path.display().to_string()),
                None,
                format!("failed to seek to end of operation log file: {err}"),
            );
            emit_op_log_diagnostic(&*diagnostic_sink, "seek_end", &je);
            je
        })?;

        Ok(Self {
            path: file_path,
            _process_lock: process_lock,
            state: Mutex::new(FileLoggerState {
                file,
                tainted_reason: None,
            }),
            diagnostic_sink,
            #[cfg(test)]
            inject_partial_write_once: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            inject_rollback_fail_once: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// 出力先ファイルパスを返す。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl OperationLogger for FileOperationLogger {
    fn record(&self, envelope: &EventEnvelope) -> Result<(), JournalError> {
        let redacted: EventEnvelope = envelope.redacted_for_operation_log();
        let mut bytes: Vec<u8> = redacted.to_json_bytes().map_err(|err| {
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

        let mut guard: MutexGuard<'_, FileLoggerState> = self.state.lock().map_err(|_| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                None,
                "operation logger mutex poisoned",
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "lock", &je);
            je
        })?;

        if let Some(ref reason) = guard.tainted_reason {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                None,
                format!("operation logger is tainted after unrecoverable partial write: {reason}"),
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "tainted", &je);
            return Err(je);
        }

        let start_offset: u64 = guard.file.seek(SeekFrom::End(0)).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                None,
                format!("failed to seek end before operation log write: {err}"),
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "seek", &je);
            je
        })?;

        let write_result: std::io::Result<()> = {
            #[cfg(test)]
            {
                if self
                    .inject_partial_write_once
                    .swap(false, std::sync::atomic::Ordering::AcqRel)
                {
                    let half: usize = (bytes.len() / 2).max(1);
                    let _ = guard.file.write_all(&bytes[..half]);
                    Err(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "injected partial jsonl write",
                    ))
                } else {
                    guard.file.write_all(&bytes).and_then(|()| guard.file.flush())
                }
            }
            #[cfg(not(test))]
            {
                guard.file.write_all(&bytes).and_then(|()| guard.file.flush())
            }
        };

        if let Err(write_err) = write_result {
            // 部分書込断片を残して次の行と結合しないよう、開始位置まで巻き戻す。
            let rollback_res: std::io::Result<()> = {
                #[cfg(test)]
                let force_rb_fail: bool = self
                    .inject_rollback_fail_once
                    .swap(false, std::sync::atomic::Ordering::AcqRel);
                #[cfg(not(test))]
                let force_rb_fail: bool = false;

                if force_rb_fail {
                    Err(std::io::Error::other("injected op log rollback failure"))
                } else {
                    guard
                        .file
                        .set_len(start_offset)
                        .and_then(|()| guard.file.seek(SeekFrom::Start(start_offset)).map(|_| ()))
                }
            };
            if let Err(rb_err) = rollback_res {
                let reason: String = format!(
                    "write failed ({write_err}) and rollback set_len({start_offset}) failed ({rb_err})"
                );
                guard.tainted_reason = Some(reason.clone());
                let je: JournalError = JournalError::new(
                    JournalErrorKind::WriteFailed,
                    Some(self.path.display().to_string()),
                    Some(start_offset),
                    reason,
                );
                emit_op_log_diagnostic(&*self.diagnostic_sink, "write_rollback_failed", &je);
                return Err(je);
            }

            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(self.path.display().to_string()),
                Some(start_offset),
                format!("failed to append to operation log (rolled back partial write): {write_err}"),
            );
            emit_op_log_diagnostic(&*self.diagnostic_sink, "write", &je);
            return Err(je);
        }

        Ok(())
    }
}

/// テスト用のインメモリ `OperationLogger` 実装（実ファイル版と同じ機密マスクを強制適用）。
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
        let redacted: EventEnvelope = envelope.redacted_for_operation_log();
        let mut guard: MutexGuard<'_, Vec<EventEnvelope>> = self
            .events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(redacted);
        Ok(())
    }
}

fn create_missing_dirs_with_mode_0700(
    target_dir: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    let mut missing: Vec<PathBuf> = Vec::new();
    let mut cur: Option<&Path> = Some(target_dir);
    while let Some(p) = cur {
        if p.as_os_str().is_empty() || p.exists() {
            break;
        }
        missing.push(p.to_path_buf());
        cur = p.parent();
    }
    missing.reverse();

    for dir in missing {
        let mut builder: DirBuilder = DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&dir).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(dir.display().to_string()),
                None,
                format!("failed to create operation log directory: {err}"),
            );
            emit_op_log_diagnostic(diagnostic_sink, "open_dir", &je);
            je
        })?;
        #[cfg(unix)]
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(dir.display().to_string()),
                None,
                format!("failed to set operation log directory mode 0700: {err}"),
            );
            emit_op_log_diagnostic(diagnostic_sink, "chmod_dir", &je);
            je
        })?;
    }
    Ok(())
}

fn validate_existing_operation_log_tail(
    file: &mut File,
    file_path: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    const TAIL_SCAN_CHUNK_BYTES: u64 = 8 * 1024;

    let file_len: u64 = file.seek(SeekFrom::End(0)).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(file_path.display().to_string()),
            None,
            format!("failed to inspect operation log length: {err}"),
        );
        emit_op_log_diagnostic(diagnostic_sink, "validate_tail_seek", &je);
        je
    })?;
    if file_len == 0 {
        return Ok(());
    }

    // 1. 末尾 1 バイトだけ先に確認し、改行で終わっていない途中切断断片を O(1) で検出する。
    let last_byte: u8 = {
        let mut buf: [u8; 1] = [0u8; 1];
        read_exact_at(
            file,
            file_len - 1,
            &mut buf,
            file_path,
            diagnostic_sink,
            "validate_tail_last_byte",
        )?;
        buf[0]
    };

    if last_byte != b'\n' {
        let (last_line_start, _): (u64, Vec<u8>) = read_trailing_line_backwards(
            file,
            file_len,
            TAIL_SCAN_CHUNK_BYTES,
            file_path,
            diagnostic_sink,
        )?;
        let je: JournalError = JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(file_path.display().to_string()),
            Some(last_line_start),
            "operation log ends with an unterminated partial line; repair or rotate the file before reopening",
        );
        emit_op_log_diagnostic(diagnostic_sink, "validate_tail_unterminated", &je);
        return Err(je);
    }

    // 2. 巨大ログでも全量読込を避けるため、末尾から固定チャンク単位で後方走査して最終行のみ検証する（#10）。
    let (last_line_start, last_line): (u64, Vec<u8>) = read_trailing_line_backwards(
        file,
        file_len - 1,
        TAIL_SCAN_CHUNK_BYTES,
        file_path,
        diagnostic_sink,
    )?;

    if let Err(err) = EventEnvelope::from_json_bytes(&last_line) {
        let je: JournalError = JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(file_path.display().to_string()),
            Some(last_line_start),
            format!(
                "operation log trailing line is corrupted JSON; repair or rotate the file before reopening: {err}"
            ),
        );
        emit_op_log_diagnostic(diagnostic_sink, "validate_tail_json", &je);
        return Err(je);
    }

    Ok(())
}

/// `end_offset`（排他）より手前を固定サイズチャンクで後方走査し、直前の改行以降の 1 行と開始オフセットを返す。
fn read_trailing_line_backwards(
    file: &mut File,
    end_offset: u64,
    chunk_size: u64,
    file_path: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(u64, Vec<u8>), JournalError> {
    let mut cursor: u64 = end_offset;
    let mut reversed_chunks: Vec<Vec<u8>> = Vec::new();
    let mut line_start_offset: u64 = 0;

    while cursor > 0 {
        let start: u64 = cursor.saturating_sub(chunk_size);
        let len_usize: usize = usize::try_from(cursor - start).unwrap_or(0);
        let mut chunk: Vec<u8> = vec![0u8; len_usize];
        read_exact_at(
            file,
            start,
            &mut chunk,
            file_path,
            diagnostic_sink,
            "validate_tail_chunk",
        )?;

        if let Some(rel_nl) = chunk.iter().rposition(|b: &u8| *b == b'\n') {
            line_start_offset = start + (rel_nl as u64) + 1;
            reversed_chunks.push(chunk[(rel_nl + 1)..].to_vec());
            break;
        }
        reversed_chunks.push(chunk);
        cursor = start;
    }

    reversed_chunks.reverse();
    let total_len: usize = reversed_chunks.iter().map(Vec::len).sum();
    let mut line: Vec<u8> = Vec::with_capacity(total_len);
    for part in reversed_chunks {
        line.extend_from_slice(&part);
    }
    Ok((line_start_offset, line))
}

fn read_exact_at(
    file: &mut File,
    offset: u64,
    buf: &mut [u8],
    file_path: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
    stage: &str,
) -> Result<(), JournalError> {
    file.seek(SeekFrom::Start(offset)).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(file_path.display().to_string()),
            Some(offset),
            format!("failed to seek operation log at offset {offset}: {err}"),
        );
        emit_op_log_diagnostic(diagnostic_sink, stage, &je);
        je
    })?;
    file.read_exact(buf).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(file_path.display().to_string()),
            Some(offset),
            format!("failed to read operation log at offset {offset}: {err}"),
        );
        emit_op_log_diagnostic(diagnostic_sink, stage, &je);
        je
    })
}

fn emit_op_log_diagnostic(sink: &dyn JournalDiagnosticSink, stage: &str, err: &JournalError) {
    let payload: serde_json::Value = json!({
        "diagnostic": "operation_logger_writer_error",
        "stage": stage,
        "kind": err.kind,
        "path": err.segment_name,
        "byte_offset": err.byte_offset,
        "message": err.message,
    });
    sink.emit_diagnostic_line(&payload.to_string());
}

#[cfg(test)]
mod tests {
    use super::{FileOperationLogger, InMemoryOperationLogger, OperationLogger};
    use crate::clock::JstDateTime;
    use crate::domain::id::{CommitSeq, TransactionId};
    use crate::logging::context::LogContext;
    use crate::logging::event::{
        EventEnvelope, LogEvent, OperationStartedPayload, TransactionPreparedPayload,
    };
    use crate::persistence::transaction::DbChange;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    /// FileOperationLogger が新規作成ディレクトリの 0700・ファイル 0600 を設定し、既存共有ディレクトリの権限を変更せず、再オープン追記できること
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
                assert_eq!(dir_mode, 0o700, "newly created operation log dir must be 0700");
                assert_eq!(file_mode, 0o600, "operation log file must be 0600");
            }

            logger.record(&env1).expect("record first event");
        }

        // 既存共有ディレクトリ（0755）にファイルを開く場合、既存ディレクトリのパーミッションを変更しないこと。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let shared_dir: PathBuf = temp_dir.path().join("shared_dir");
            fs::create_dir(&shared_dir).unwrap();
            fs::set_permissions(&shared_dir, fs::Permissions::from_mode(0o755)).unwrap();
            let shared_log: PathBuf = shared_dir.join("application.jsonl");
            let _shared_logger: FileOperationLogger =
                FileOperationLogger::open_default(&shared_log).expect("open in shared dir");
            let shared_mode: u32 = fs::metadata(&shared_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                shared_mode, 0o755,
                "existing shared parent directory mode must not be altered"
            );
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

    /// OperationLogger が transaction.prepared 内の password_hash / email_hash を強制マスクして出力すること
    #[test]
    fn operation_logger_redacts_sensitive_fields_before_writing() {
        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let log_path: PathBuf = temp_dir.path().join("application.jsonl");
        let file_logger: FileOperationLogger =
            FileOperationLogger::open_default(&log_path).expect("open logger");
        let mem_logger: InMemoryOperationLogger = InMemoryOperationLogger::new();

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 10, 15, 0, 0).unwrap();
        let change: DbChange = DbChange::from_buffer_row(
            0,
            "users".to_string(),
            "INSERT",
            r#"{"id":1}"#,
            None,
            Some(r#"{"id":1,"username":"alice","email_hash":"secret_email","password_hash":"argon2_secret_hash"}"#),
        )
        .unwrap();

        let env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::TransactionPrepared(TransactionPreparedPayload {
                transaction_id: TransactionId::new_v4(),
                provisional_commit_seq: CommitSeq::new(1).unwrap(),
                operation_name: "CreateUser".to_string(),
                changes: vec![change],
            }),
        );

        file_logger.record(&env).expect("record to file");
        mem_logger.record(&env).expect("record to mem");

        let raw_file: String = fs::read_to_string(&log_path).expect("read file");
        assert!(!raw_file.contains("argon2_secret_hash"));
        assert!(!raw_file.contains("secret_email"));
        assert!(raw_file.contains("[REDACTED]"));
        assert!(raw_file.contains("alice"));

        let mem_json: String = serde_json::to_string(&mem_logger.snapshot()[0]).unwrap();
        assert!(!mem_json.contains("argon2_secret_hash"));
        assert!(mem_json.contains("[REDACTED]"));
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

    /// FileOperationLogger が部分書込失敗時に set_len 巻き戻しを行い、後続行が破損せず JSONL として読み戻せること（#10）
    #[test]
    fn file_operation_logger_rolls_back_partial_write_and_taints_on_rollback_failure() {
        use crate::error::{JournalError, JournalErrorKind};
        use std::sync::atomic::Ordering;

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let log_path: PathBuf = temp_dir.path().join("application.jsonl");
        let logger: FileOperationLogger =
            FileOperationLogger::open_default(&log_path).expect("open logger");

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 14, 23, 10, 0, 0).unwrap();
        let env1: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "Line1".to_string(),
            }),
        );
        let env_fail: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "PartialLine".to_string(),
            }),
        );
        let env2: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "Line2".to_string(),
            }),
        );

        logger.record(&env1).expect("record line 1");
        logger.inject_partial_write_once.store(true, Ordering::Release);
        let err: JournalError = logger
            .record(&env_fail)
            .expect_err("partial write must fail");
        assert_eq!(err.kind, JournalErrorKind::WriteFailed);

        // 巻き戻し後の追記が 2 行目として正常な JSONL になること。
        logger.record(&env2).expect("record line 2 after rollback");

        let content: String = fs::read_to_string(&log_path).expect("read log");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(serde_json::from_str::<EventEnvelope>(lines[0]).unwrap(), env1);
        assert_eq!(serde_json::from_str::<EventEnvelope>(lines[1]).unwrap(), env2);

        // 巻き戻し失敗時は tainted になり以降の record を拒否すること。
        logger.inject_partial_write_once.store(true, Ordering::Release);
        logger.inject_rollback_fail_once.store(true, Ordering::Release);
        let rb_err: JournalError = logger.record(&env_fail).expect_err("rollback fail");
        assert_eq!(rb_err.kind, JournalErrorKind::WriteFailed);
        let tainted_err: JournalError = logger
            .record(&env2)
            .expect_err("tainted operation logger must reject writes");
        assert!(tainted_err.message.contains("tainted"));

        // 巻き戻し失敗で断片が残った状態でロガーを閉じて再オープンしても、破損末尾を検知して拒否すること。
        drop(logger);
        let reopen_err: JournalError = match FileOperationLogger::open_default(&log_path) {
            Ok(_) => panic!("reopening operation log with truncated trailing fragment must fail"),
            Err(e) => e,
        };
        assert_eq!(reopen_err.kind, JournalErrorKind::CorruptionDetected);
        assert!(reopen_err.message.contains("unterminated"));
    }

    /// 同一の運用ログファイルへの二重オープンが排他ロックで拒否され、クローズ後に再オープンできること（#10）
    #[test]
    fn file_operation_logger_rejects_duplicate_open_until_dropped() {
        use crate::error::{JournalError, JournalErrorKind};

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let log_path: PathBuf = temp_dir.path().join("application.jsonl");

        {
            let _first: FileOperationLogger =
                FileOperationLogger::open_default(&log_path).expect("first open");
            let dup_err: JournalError = match FileOperationLogger::open_default(&log_path) {
                Ok(_) => panic!("duplicate open on same operation log file must fail"),
                Err(e) => e,
            };
            assert_eq!(dup_err.kind, JournalErrorKind::Io);
            assert!(dup_err.message.contains("already open"));
        }

        let _reopened: FileOperationLogger =
            FileOperationLogger::open_default(&log_path).expect("reopen after drop must succeed");
    }

    /// 複数チャンク（8 KiB 超）の運用ログでも末尾チャンク走査で正常再オープンでき、改行付き破損最終行は拒否すること（#10）
    #[test]
    fn file_operation_logger_validates_large_tail_across_chunks_and_rejects_corrupt_final_json() {
        use crate::error::{JournalError, JournalErrorKind};

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let log_path: PathBuf = temp_dir.path().join("large_application.jsonl");
        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 16, 23, 30, 0, 0).unwrap();

        // 8 KiB チャンク境界を跨ぐ単一ロング行＋複数行を書き込む。
        let large_op_name: String = "LargeOp_".to_string() + &"X".repeat(12_000);
        let large_env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: large_op_name,
            }),
        );
        {
            let logger: FileOperationLogger =
                FileOperationLogger::open_default(&log_path).expect("open");
            logger.record(&large_env).expect("record large line 1");
            logger.record(&large_env).expect("record large line 2");
        }
        assert!(fs::metadata(&log_path).unwrap().len() > 24_000);

        // チャンク境界を跨ぐ最終行でも正常に再オープンできること。
        {
            let reopened: FileOperationLogger =
                FileOperationLogger::open_default(&log_path).expect("reopen large valid log");
            let small_env: EventEnvelope = EventEnvelope::new(
                ts,
                LogContext::empty(),
                LogEvent::OperationStarted(OperationStartedPayload {
                    operation_name: "AfterLargeReopen".to_string(),
                }),
            );
            reopened.record(&small_env).expect("append after reopen");
        }

        // 末尾に改行付きの破損 JSON 行が混入していた場合は再オープンで CorruptionDetected になること。
        {
            use std::io::Write;
            let mut raw: fs::File = fs::OpenOptions::new().append(true).open(&log_path).unwrap();
            raw.write_all(b"{corrupted_json_line\n").unwrap();
            raw.flush().unwrap();
        }
        let corrupt_err: JournalError = match FileOperationLogger::open_default(&log_path) {
            Ok(_) => panic!("reopening log with corrupted final JSON line must fail"),
            Err(e) => e,
        };
        assert_eq!(corrupt_err.kind, JournalErrorKind::CorruptionDetected);
        assert!(corrupt_err.message.contains("corrupted JSON"));
    }
}
