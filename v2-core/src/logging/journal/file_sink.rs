//! 実ファイル版 追記専用 RecoveryJournal シンク（`FileJournalSink`）。
//!
//! 設計仕様（§8 / §10 / 03_phase0 §2.2）の実装要件:
//! - 単一 Writer（`Mutex` 直列化）により、並行書き込みでもレコードが混線しない。
//! - 各レコードは `<byte_len_dec> <sha256_hex> <utf8_json>\n` でフレーミングする。
//! - アクティブファイルは `recovery-NNNNNN.open`、確定済みは `recovery-NNNNNN.jsonl` とする。
//! - サイズローテーション上限（既定 64 MiB）を超過する追記の**直前**に、
//!   `.open` の `sync_all()` → `.jsonl` への `rename()` → 親ディレクトリ `fsync` →
//!   新 `.open` 生成 → 親ディレクトリ `fsync` を行い、単一レコードを途中で分割しない。
//! - Unix 環境ではディレクトリ `0700`・セグメントファイル `0600` を強制する。
//! - Journal Writer 自身が失敗した場合は、独立した診断チャネル（既定: `stderr` 構造化 JSON）へ出力する。

use crate::error::{JournalError, JournalErrorKind};
use crate::logging::journal::framing::encode_frame;
use crate::logging::journal::sink::{
    JournalSink, JournalWriteReceipt, DEFAULT_ROTATION_THRESHOLD_BYTES,
};
use serde_json::json;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

/// Journal Writer 障害時に独立チャネルへ診断メッセージを送出するトレイト。
pub trait JournalDiagnosticSink: Send + Sync {
    /// 構造化された JSON 診断行を出力する。
    fn emit_diagnostic_line(&self, line: &str);
}

/// 既定の診断出力先（プロセス標準エラー出力 `stderr`）。
#[derive(Debug, Default)]
pub struct StderrDiagnosticSink;

impl JournalDiagnosticSink for StderrDiagnosticSink {
    fn emit_diagnostic_line(&self, line: &str) {
        let mut stderr: std::io::Stderr = std::io::stderr();
        let _ = writeln!(stderr, "{line}");
    }
}

/// テスト用に診断行をメモリ回収する `JournalDiagnosticSink` 実装。
#[derive(Debug, Default)]
pub struct InMemoryDiagnosticSink {
    lines: Mutex<Vec<String>>,
}

impl InMemoryDiagnosticSink {
    /// 空のメモリ診断シンクを生成する。
    pub fn new() -> Self {
        Self {
            lines: Mutex::new(Vec::new()),
        }
    }

    /// これまで記録された全診断行のクローンを返す。
    pub fn snapshot(&self) -> Vec<String> {
        let guard: MutexGuard<'_, Vec<String>> = self
            .lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clone()
    }
}

impl JournalDiagnosticSink for InMemoryDiagnosticSink {
    fn emit_diagnostic_line(&self, line: &str) {
        let mut guard: MutexGuard<'_, Vec<String>> = self
            .lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(line.to_string());
    }
}

/// セグメントファイル名 `recovery-NNNNNN.open` または `recovery-NNNNNN.jsonl` を解析する。
/// 6 桁ゼロ埋めを標準とし、1,000,000 以上（7 桁以上・先頭ゼロなし）の連番も受理する。
pub(crate) fn parse_segment_filename(name: &str) -> Option<(u64, bool)> {
    let rest: &str = name.strip_prefix("recovery-")?;
    let (num_str, is_open): (&str, bool) = if let Some(s) = rest.strip_suffix(".open") {
        (s, true)
    } else if let Some(s) = rest.strip_suffix(".jsonl") {
        (s, false)
    } else {
        return None;
    };

    if num_str.len() < 6 || !num_str.bytes().all(|b: u8| b.is_ascii_digit()) {
        return None;
    }
    if num_str.len() > 6 && num_str.starts_with('0') {
        return None;
    }
    let seq: u64 = num_str.parse::<u64>().ok()?;
    if seq >= 1 {
        Some((seq, is_open))
    } else {
        None
    }
}

/// セグメント番号からアクティブ（`.open`）ファイル名を生成する。
pub fn format_open_segment_name(seq: u64) -> String {
    format!("recovery-{seq:06}.open")
}

/// セグメント番号から確定済み（`.jsonl`）ファイル名を生成する。
pub fn format_finalized_segment_name(seq: u64) -> String {
    format!("recovery-{seq:06}.jsonl")
}

struct ActiveWriterState {
    seq: u64,
    segment_name: String,
    path: PathBuf,
    file: File,
    current_size: u64,
}

/// 実ファイルへ追記・`sync_all`・サイズローテーションを行う `JournalSink` 実装。
pub struct FileJournalSink {
    journal_dir: PathBuf,
    rotation_threshold_bytes: u64,
    diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    writer: Mutex<ActiveWriterState>,
}

impl FileJournalSink {
    /// 既定の 64 MiB ローテーション上限・`stderr` 診断出力で `FileJournalSink` を開く。
    pub fn open_default(journal_dir: impl AsRef<Path>) -> Result<Self, JournalError> {
        Self::open_with_options(
            journal_dir,
            DEFAULT_ROTATION_THRESHOLD_BYTES,
            Arc::new(StderrDiagnosticSink),
        )
    }

    /// 任意のローテーション上限および診断出力先を指定して `FileJournalSink` を開く。
    pub fn open_with_options(
        journal_dir: impl AsRef<Path>,
        rotation_threshold_bytes: u64,
        diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    ) -> Result<Self, JournalError> {
        if rotation_threshold_bytes == 0 {
            return Err(JournalError::new(
                JournalErrorKind::Io,
                None,
                None,
                "rotation_threshold_bytes must be >= 1",
            ));
        }

        let dir_path: PathBuf = journal_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir_path).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(dir_path.display().to_string()),
                None,
                format!("failed to create journal directory: {err}"),
            );
            emit_diagnostic(&*diagnostic_sink, "open_dir", &je);
            je
        })?;
        enforce_dir_mode_0700(&dir_path, &*diagnostic_sink)?;

        let mut max_finalized_seq: u64 = 0;
        let mut open_segments: Vec<(u64, String, PathBuf)> = Vec::new();

        let entries: fs::ReadDir = fs::read_dir(&dir_path).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(dir_path.display().to_string()),
                None,
                format!("failed to scan journal directory: {err}"),
            );
            emit_diagnostic(&*diagnostic_sink, "scan_dir", &je);
            je
        })?;

        for entry_res in entries {
            let entry: fs::DirEntry = entry_res.map_err(|err| {
                JournalError::new(
                    JournalErrorKind::Io,
                    Some(dir_path.display().to_string()),
                    None,
                    format!("failed to read journal directory entry: {err}"),
                )
            })?;
            let file_name_os: std::ffi::OsString = entry.file_name();
            let Some(file_name) = file_name_os.to_str() else {
                continue;
            };
            if let Some((seq, is_open)) = parse_segment_filename(file_name) {
                if is_open {
                    open_segments.push((seq, file_name.to_string(), entry.path()));
                } else if seq > max_finalized_seq {
                    max_finalized_seq = seq;
                }
            }
        }

        if open_segments.len() > 1 {
            let je: JournalError = JournalError::new(
                JournalErrorKind::CorruptionDetected,
                Some(dir_path.display().to_string()),
                None,
                format!(
                    "multiple active .open journal segments found ({})",
                    open_segments.len()
                ),
            );
            emit_diagnostic(&*diagnostic_sink, "open_dir", &je);
            return Err(je);
        }

        let state: ActiveWriterState = if let Some((open_seq, seg_name, open_path)) =
            open_segments.pop()
        {
            if open_seq <= max_finalized_seq {
                let je: JournalError = JournalError::new(
                    JournalErrorKind::CorruptionDetected,
                    Some(seg_name),
                    None,
                    format!(
                        "active .open segment seq={open_seq} is not greater than finalized seq={max_finalized_seq}"
                    ),
                );
                emit_diagnostic(&*diagnostic_sink, "open_segment", &je);
                return Err(je);
            }
            open_existing_segment(open_seq, seg_name, open_path, &*diagnostic_sink)?
        } else {
            let next_seq: u64 = max_finalized_seq.saturating_add(1);
            create_new_segment(&dir_path, next_seq, &*diagnostic_sink)?
        };

        Ok(Self {
            journal_dir: dir_path,
            rotation_threshold_bytes,
            diagnostic_sink,
            writer: Mutex::new(state),
        })
    }

    /// ジャーナルディレクトリのパスを返す。
    pub fn journal_dir(&self) -> &Path {
        &self.journal_dir
    }

    /// 現在のアクティブセグメント名を返す。
    pub fn active_segment_name(&self) -> String {
        let guard: MutexGuard<'_, ActiveWriterState> = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.segment_name.clone()
    }

    /// 現在のアクティブセグメントのバイトサイズを返す。
    pub fn active_segment_size(&self) -> u64 {
        let guard: MutexGuard<'_, ActiveWriterState> = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.current_size
    }

    /// 構造化診断メッセージを独立診断シンクへ直接送出する。
    pub fn emit_writer_diagnostic(&self, stage: &str, err: &JournalError) {
        emit_diagnostic(&*self.diagnostic_sink, stage, err);
    }
}

impl JournalSink for FileJournalSink {
    fn append_record(&self, payload_utf8_json: &[u8]) -> Result<JournalWriteReceipt, JournalError> {
        let frame: Vec<u8> = encode_frame(payload_utf8_json)?;
        let frame_len_u64: u64 = frame.len() as u64;

        let mut state: MutexGuard<'_, ActiveWriterState> = self.writer.lock().map_err(|_| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                None,
                None,
                "journal writer mutex poisoned",
            );
            emit_diagnostic(&*self.diagnostic_sink, "lock", &je);
            je
        })?;

        let mut rotated: bool = false;
        // 既存レコードが 1 件以上あり、今回のフレーム追記で上限を超える場合は追記前にローテーションする。
        // 単一レコードが上限を超える場合でも途中分割は行わない。
        if state.current_size > 0
            && state.current_size.saturating_add(frame_len_u64) > self.rotation_threshold_bytes
        {
            rotate_segment(&self.journal_dir, &mut state, &*self.diagnostic_sink)?;
            rotated = true;
        }

        let byte_offset: u64 = state.current_size;
        state.file.write_all(&frame).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(state.segment_name.clone()),
                Some(byte_offset),
                format!("failed to write framed journal record: {err}"),
            );
            emit_diagnostic(&*self.diagnostic_sink, "append_record", &je);
            je
        })?;

        state.current_size = state.current_size.saturating_add(frame_len_u64);

        Ok(JournalWriteReceipt {
            segment_name: state.segment_name.clone(),
            byte_offset,
            bytes_written: frame_len_u64,
            rotated,
        })
    }

    fn sync(&self) -> Result<(), JournalError> {
        let state: MutexGuard<'_, ActiveWriterState> = self.writer.lock().map_err(|_| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::SyncFailed,
                None,
                None,
                "journal writer mutex poisoned during sync",
            );
            emit_diagnostic(&*self.diagnostic_sink, "sync", &je);
            je
        })?;

        state.file.sync_all().map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::SyncFailed,
                Some(state.segment_name.clone()),
                Some(state.current_size),
                format!("failed to sync journal segment: {err}"),
            );
            emit_diagnostic(&*self.diagnostic_sink, "sync", &je);
            je
        })
    }
}

fn rotate_segment(
    journal_dir: &Path,
    state: &mut ActiveWriterState,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    // 1. 現在の .open ファイルをディスクへ完全同期する。
    state.file.sync_all().map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::RotationFailed,
            Some(state.segment_name.clone()),
            Some(state.current_size),
            format!("failed to sync .open segment before rotation: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "rotate_sync_old", &je);
        je
    })?;

    // 2. .open -> .jsonl へ原子的にリネームする。
    let finalized_name: String = format_finalized_segment_name(state.seq);
    let finalized_path: PathBuf = journal_dir.join(&finalized_name);
    fs::rename(&state.path, &finalized_path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::RotationFailed,
            Some(state.segment_name.clone()),
            Some(state.current_size),
            format!("failed to rename {} to {}: {err}", state.segment_name, finalized_name),
        );
        emit_diagnostic(diagnostic_sink, "rotate_rename", &je);
        je
    })?;

    // 3. 親ディレクトリを fsync してリネーム結果を永続化する。
    fsync_dir(journal_dir, &finalized_name, diagnostic_sink)?;

    // 4. 次番号の新しい .open セグメントを 0600 で作成し、再度親ディレクトリを fsync する。
    let next_seq: u64 = state.seq.saturating_add(1);
    let next_state: ActiveWriterState = create_new_segment(journal_dir, next_seq, diagnostic_sink)?;
    *state = next_state;
    Ok(())
}

fn open_existing_segment(
    seq: u64,
    segment_name: String,
    path: PathBuf,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<ActiveWriterState, JournalError> {
    let mut opts: OpenOptions = OpenOptions::new();
    opts.create(false).append(true).read(true);
    let file: File = opts.open(&path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(segment_name.clone()),
            None,
            format!("failed to open existing .open journal segment: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "open_existing_segment", &je);
        je
    })?;
    enforce_file_mode_0600(&path, &segment_name, diagnostic_sink)?;

    let metadata: fs::Metadata = file.metadata().map_err(|err| {
        JournalError::new(
            JournalErrorKind::Io,
            Some(segment_name.clone()),
            None,
            format!("failed to stat journal segment: {err}"),
        )
    })?;

    Ok(ActiveWriterState {
        seq,
        segment_name,
        path,
        file,
        current_size: metadata.len(),
    })
}

fn create_new_segment(
    journal_dir: &Path,
    seq: u64,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<ActiveWriterState, JournalError> {
    let segment_name: String = format_open_segment_name(seq);
    let path: PathBuf = journal_dir.join(&segment_name);

    let mut opts: OpenOptions = OpenOptions::new();
    opts.create_new(true).append(true).read(true);
    #[cfg(unix)]
    opts.mode(0o600);

    let file: File = opts.open(&path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::RotationFailed,
            Some(segment_name.clone()),
            Some(0),
            format!("failed to create new .open journal segment: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "create_new_segment", &je);
        je
    })?;
    enforce_file_mode_0600(&path, &segment_name, diagnostic_sink)?;
    fsync_dir(journal_dir, &segment_name, diagnostic_sink)?;

    Ok(ActiveWriterState {
        seq,
        segment_name,
        path,
        file,
        current_size: 0,
    })
}

fn fsync_dir(
    dir_path: &Path,
    segment_name: &str,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    let dir_file: File = File::open(dir_path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::SyncFailed,
            Some(segment_name.to_string()),
            None,
            format!("failed to open journal directory for fsync: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "fsync_dir_open", &je);
        je
    })?;
    dir_file.sync_all().map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::SyncFailed,
            Some(segment_name.to_string()),
            None,
            format!("failed to fsync journal directory: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "fsync_dir", &je);
        je
    })
}

#[cfg(unix)]
fn enforce_dir_mode_0700(
    dir_path: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    fs::set_permissions(dir_path, fs::Permissions::from_mode(0o700)).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(dir_path.display().to_string()),
            None,
            format!("failed to set journal directory mode 0700: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "chmod_dir", &je);
        je
    })
}

#[cfg(not(unix))]
fn enforce_dir_mode_0700(
    _dir_path: &Path,
    _diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    Ok(())
}

#[cfg(unix)]
fn enforce_file_mode_0600(
    file_path: &Path,
    segment_name: &str,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    fs::set_permissions(file_path, fs::Permissions::from_mode(0o600)).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(segment_name.to_string()),
            None,
            format!("failed to set journal file mode 0600: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "chmod_file", &je);
        je
    })
}

#[cfg(not(unix))]
fn enforce_file_mode_0600(
    _file_path: &Path,
    _segment_name: &str,
    _diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    Ok(())
}

fn emit_diagnostic(sink: &dyn JournalDiagnosticSink, stage: &str, err: &JournalError) {
    let payload: serde_json::Value = json!({
        "diagnostic": "recovery_journal_writer_error",
        "stage": stage,
        "kind": err.kind,
        "segment_name": err.segment_name,
        "byte_offset": err.byte_offset,
        "message": err.message,
    });
    sink.emit_diagnostic_line(&payload.to_string());
}

#[cfg(test)]
mod tests {
    use super::{
        parse_segment_filename, FileJournalSink, InMemoryDiagnosticSink,
    };
    use crate::error::{JournalError, JournalErrorKind};
    use std::sync::Arc;
    use tempfile::TempDir;

    /// セグメントファイル名パーサが 6 桁・7 桁以上を受理し、0 番・先頭ゼロ 7 桁・無関係ファイルを拒否すること
    #[test]
    fn parses_valid_segment_filenames_and_rejects_invalid_or_unrelated_names() {
        assert_eq!(
            parse_segment_filename("recovery-000001.open"),
            Some((1, true))
        );
        assert_eq!(
            parse_segment_filename("recovery-999999.jsonl"),
            Some((999_999, false))
        );
        assert_eq!(
            parse_segment_filename("recovery-1000000.open"),
            Some((1_000_000, true))
        );

        // 0 番・桁数不足・7 桁先頭ゼロ・無関係ファイルはすべて None。
        assert_eq!(parse_segment_filename("recovery-000000.open"), None);
        assert_eq!(parse_segment_filename("recovery-00001.open"), None);
        assert_eq!(parse_segment_filename("recovery-0100000.open"), None);
        assert_eq!(parse_segment_filename(".DS_Store"), None);
        assert_eq!(parse_segment_filename("README.md"), None);
    }

    /// rotation_threshold_bytes == 0 での FileJournalSink オープンが拒否されること
    #[test]
    fn rejects_zero_rotation_threshold_bytes() {
        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
        let err: JournalError =
            match FileJournalSink::open_with_options(temp_dir.path(), 0, diag) {
                Ok(_) => panic!("zero rotation threshold must fail"),
                Err(e) => e,
            };
        assert_eq!(err.kind, JournalErrorKind::Io);
        assert!(err.message.contains("rotation_threshold_bytes"));
    }
}
