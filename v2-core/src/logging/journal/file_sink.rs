//! 実ファイル版 追記専用 RecoveryJournal シンク（`FileJournalSink`）。
//!
//! 設計仕様（§8 / §10 / 03_phase0 §2.2）の実装要件:
//! - ディレクトリ単位の排他ロック（OS ファイルロック `.writer.lock` ＋プロセス内排他）により、
//!   同一ディレクトリに対する二重オープンを確実に拒否する（`Arc` 共有での並行追記は直列化維持）。
//! - 各レコードは `<byte_len_dec> <sha256_hex> <utf8_json>\n` でフレーミングする。
//! - アクティブファイルは `recovery-NNNNNN.open`、確定済みは `recovery-NNNNNN.jsonl`、
//!   クラッシュ等による未検証・破損残留ファイルは無改変のまま `recovery-NNNNNN.unclean` へ隔離する。
//! - 新規ディレクトリ作成時は親ディレクトリも含めて `fsync` する。
//! - `write_all` の部分書込失敗時は排他保持のまま開始位置へ `set_len`＋`sync_all` で巻き戻し、
//!   巻き戻し自体も失敗した場合は修復まで以降の追記を拒否する（`Tainted`）。
//! - ローテーション途中で `fsync_dir` や新 `.open` 作成に失敗した場合は `PendingRotation` 状態へ
//!   移行し、次回呼び出しで残り工程を安全に再開してから追記を許可する。
//! - Unix 環境ではディレクトリ `0700`・セグメントファイル `0600` を強制する。

use crate::error::{JournalError, JournalErrorKind};
use crate::logging::event::EventEnvelope;
use crate::logging::journal::framing::{decode_next_frame, encode_frame};
use crate::logging::journal::sink::{
    JournalSink, JournalWriteReceipt, DEFAULT_ROTATION_THRESHOLD_BYTES,
};
use serde_json::json;
use std::collections::HashSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

/// 同一プロセス内での二重オープンを防ぐアクティブジャーナルディレクトリ集合。
static ACTIVE_JOURNAL_DIRS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn active_journal_dirs() -> &'static Mutex<HashSet<PathBuf>> {
    ACTIVE_JOURNAL_DIRS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// セグメントファイルの種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentKind {
    Open,
    Finalized,
    Unclean,
}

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

/// セグメントファイル名 `recovery-NNNNNN.{open,jsonl,unclean}` を解析する。
/// 6 桁ゼロ埋めを標準とし、1,000,000 以上（7 桁以上・先頭ゼロなし）の連番も受理する。
pub(crate) fn parse_segment_filename(name: &str) -> Option<(u64, SegmentKind)> {
    let rest: &str = name.strip_prefix("recovery-")?;
    let (num_str, kind): (&str, SegmentKind) = if let Some(s) = rest.strip_suffix(".open") {
        (s, SegmentKind::Open)
    } else if let Some(s) = rest.strip_suffix(".jsonl") {
        (s, SegmentKind::Finalized)
    } else if let Some(s) = rest.strip_suffix(".unclean") {
        (s, SegmentKind::Unclean)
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
        Some((seq, kind))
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

/// セグメント番号から未検証隔離済み（`.unclean`）ファイル名を生成する。
pub fn format_unclean_segment_name(seq: u64) -> String {
    format!("recovery-{seq:06}.unclean")
}

struct DirectoryLockGuard {
    canonical_dir: PathBuf,
    _lock_file: File,
}

impl Drop for DirectoryLockGuard {
    fn drop(&mut self) {
        let mut dirs: MutexGuard<'_, HashSet<PathBuf>> = active_journal_dirs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        dirs.remove(&self.canonical_dir);
    }
}

struct OpenSegment {
    seq: u64,
    segment_name: String,
    path: PathBuf,
    file: File,
    current_size: u64,
}

enum WriterState {
    /// 通常追記可能状態。
    Ready(OpenSegment),
    /// `.open -> .jsonl` のリネームは完了したが、親ディレクトリ同期または新 `.open` 作成が未完了。
    PendingRotation {
        finalized_seq: u64,
        rename_dir_synced: bool,
    },
    /// 部分書込の巻き戻しに失敗し、修復完了まで以降の追記を拒否する状態。
    Tainted { reason: String },
}

/// 実ファイルへ追記・`sync_all`・サイズローテーションを行う `JournalSink` 実装。
pub struct FileJournalSink {
    journal_dir: PathBuf,
    rotation_threshold_bytes: u64,
    diagnostic_sink: Arc<dyn JournalDiagnosticSink>,
    _dir_lock: DirectoryLockGuard,
    writer: Mutex<WriterState>,
    #[cfg(test)]
    inject_partial_write_once: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    inject_rollback_fail_once: std::sync::atomic::AtomicBool,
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
        create_dir_all_durable(&dir_path, &*diagnostic_sink)?;
        enforce_dir_mode_0700(&dir_path, &*diagnostic_sink)?;

        // ディレクトリ走査前に排他ロック（プロセス内 + OS ファイルロック）を取得する。
        let dir_lock: DirectoryLockGuard = acquire_directory_lock(&dir_path, &*diagnostic_sink)?;

        let mut max_closed_seq: u64 = 0;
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
            if let Some((seq, kind)) = parse_segment_filename(file_name) {
                match kind {
                    SegmentKind::Open => {
                        open_segments.push((seq, file_name.to_string(), entry.path()));
                    }
                    SegmentKind::Finalized | SegmentKind::Unclean => {
                        if seq > max_closed_seq {
                            max_closed_seq = seq;
                        }
                    }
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

        let open_seg: OpenSegment = if let Some((open_seq, seg_name, open_path)) =
            open_segments.pop()
        {
            if open_seq <= max_closed_seq {
                let je: JournalError = JournalError::new(
                    JournalErrorKind::CorruptionDetected,
                    Some(seg_name),
                    None,
                    format!(
                        "active .open segment seq={open_seq} is not greater than closed seq={max_closed_seq}"
                    ),
                );
                emit_diagnostic(&*diagnostic_sink, "open_segment", &je);
                return Err(je);
            }

            // 既存 .open の全フレーム整合性を検証する。
            // 途中切断・破損（CorruptionDetected）が見つかった場合のみ元ファイルを無改変のまま
            // .unclean へ隔離し、新規 .open（連番 +1）へ安全に切り替える（案 6-2）。
            // 権限不足や一時 I/O 障害（Io 等）は破損と誤認せず、そのままオープン失敗として返す。
            match validate_open_segment_frames(&seg_name, &open_path) {
                Ok(()) => open_existing_segment(open_seq, seg_name, open_path, &*diagnostic_sink)?,
                Err(corrupt_err) if corrupt_err.kind == JournalErrorKind::CorruptionDetected => {
                    quarantine_unclean_segment(
                        &dir_path,
                        open_seq,
                        &seg_name,
                        &open_path,
                        &corrupt_err,
                        &*diagnostic_sink,
                    )?;
                    let next_seq: u64 = open_seq.saturating_add(1);
                    create_new_segment(&dir_path, next_seq, &*diagnostic_sink)?
                }
                Err(io_err) => {
                    emit_diagnostic(&*diagnostic_sink, "validate_open_segment", &io_err);
                    return Err(io_err);
                }
            }
        } else {
            let next_seq: u64 = max_closed_seq.saturating_add(1);
            create_new_segment(&dir_path, next_seq, &*diagnostic_sink)?
        };

        Ok(Self {
            journal_dir: dir_path,
            rotation_threshold_bytes,
            diagnostic_sink,
            _dir_lock: dir_lock,
            writer: Mutex::new(WriterState::Ready(open_seg)),
            #[cfg(test)]
            inject_partial_write_once: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            inject_rollback_fail_once: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// ジャーナルディレクトリのパスを返す。
    pub fn journal_dir(&self) -> &Path {
        &self.journal_dir
    }

    /// 現在のアクティブセグメント名を返す（ローテーション再開待ち／Tainted 時は状態名を返す）。
    pub fn active_segment_name(&self) -> String {
        let guard: MutexGuard<'_, WriterState> = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &*guard {
            WriterState::Ready(seg) => seg.segment_name.clone(),
            WriterState::PendingRotation { finalized_seq, .. } => {
                format_open_segment_name(finalized_seq.saturating_add(1))
            }
            WriterState::Tainted { .. } => "<tainted>".to_string(),
        }
    }

    /// 現在のアクティブセグメントのバイトサイズを返す。
    pub fn active_segment_size(&self) -> u64 {
        let guard: MutexGuard<'_, WriterState> = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &*guard {
            WriterState::Ready(seg) => seg.current_size,
            WriterState::PendingRotation { .. } | WriterState::Tainted { .. } => 0,
        }
    }

    /// 構造化診断メッセージを独立診断シンクへ直接送出する。
    pub fn emit_writer_diagnostic(&self, stage: &str, err: &JournalError) {
        emit_diagnostic(&*self.diagnostic_sink, stage, err);
    }

    /// テスト用: ローテーション途中失敗（`PendingRotation`）からの再開挙動を検証するための内部フック。
    #[cfg(test)]
    fn force_pending_rotation_for_test(&self, finalized_seq: u64, rename_dir_synced: bool) {
        let mut guard: MutexGuard<'_, WriterState> = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = WriterState::PendingRotation {
            finalized_seq,
            rename_dir_synced,
        };
    }
}

impl JournalSink for FileJournalSink {
    fn append_record(&self, payload_utf8_json: &[u8]) -> Result<JournalWriteReceipt, JournalError> {
        let frame: Vec<u8> = encode_frame(payload_utf8_json)?;
        let frame_len_u64: u64 = frame.len() as u64;

        let mut state: MutexGuard<'_, WriterState> = self.writer.lock().map_err(|_| {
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
        // もし前回のローテーション途中で失敗していたら、ここで残り工程を完遂する。
        if matches!(&*state, WriterState::PendingRotation { .. }) {
            complete_pending_rotation(&self.journal_dir, &mut state, &*self.diagnostic_sink)?;
            rotated = true;
        }

        if let WriterState::Tainted { ref reason } = *state {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                None,
                None,
                format!("journal writer is tainted after unrecoverable partial write: {reason}"),
            );
            emit_diagnostic(&*self.diagnostic_sink, "tainted", &je);
            return Err(je);
        }

        // 既存レコードが 1 件以上あり、今回のフレーム追記で上限を超える場合は追記前にローテーションする。
        let needs_rotation: bool = match &*state {
            WriterState::Ready(seg) => {
                seg.current_size > 0
                    && seg.current_size.saturating_add(frame_len_u64)
                        > self.rotation_threshold_bytes
            }
            _ => false,
        };

        if needs_rotation {
            rotate_segment(&self.journal_dir, &mut state, &*self.diagnostic_sink)?;
            rotated = true;
        }

        let seg: &mut OpenSegment = match &mut *state {
            WriterState::Ready(seg) => seg,
            _ => unreachable!("state must be Ready after rotation check"),
        };

        let byte_offset: u64 = seg.current_size;
        if let Err(seek_err) = seg.file.seek(SeekFrom::Start(byte_offset)) {
            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(seg.segment_name.clone()),
                Some(byte_offset),
                format!("failed to seek journal segment before write: {seek_err}"),
            );
            emit_diagnostic(&*self.diagnostic_sink, "append_seek", &je);
            return Err(je);
        }

        let write_result: std::io::Result<()> = {
            #[cfg(test)]
            {
                if self
                    .inject_partial_write_once
                    .swap(false, std::sync::atomic::Ordering::AcqRel)
                {
                    let half: usize = (frame.len() / 2).max(1);
                    let _ = seg.file.write_all(&frame[..half]);
                    Err(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "injected partial frame write",
                    ))
                } else {
                    seg.file.write_all(&frame)
                }
            }
            #[cfg(not(test))]
            {
                seg.file.write_all(&frame)
            }
        };

        if let Err(write_err) = write_result {
            let seg_name: String = seg.segment_name.clone();
            // 部分書込断片を放置すると後続レコードも復元不能になるため、開始位置へ巻き戻して同期する。
            let rollback_res: std::io::Result<()> = {
                #[cfg(test)]
                let force_rb_fail: bool = self
                    .inject_rollback_fail_once
                    .swap(false, std::sync::atomic::Ordering::AcqRel);
                #[cfg(not(test))]
                let force_rb_fail: bool = false;

                if force_rb_fail {
                    Err(std::io::Error::other("injected rollback set_len failure"))
                } else {
                    seg.file
                        .set_len(byte_offset)
                        .and_then(|()| seg.file.seek(SeekFrom::Start(byte_offset)).map(|_| ()))
                        .and_then(|()| seg.file.sync_all())
                }
            };

            if let Err(rb_err) = rollback_res {
                let reason: String = format!(
                    "write failed ({write_err}) and rollback to offset {byte_offset} failed ({rb_err})"
                );
                *state = WriterState::Tainted {
                    reason: reason.clone(),
                };
                let je: JournalError = JournalError::new(
                    JournalErrorKind::WriteFailed,
                    Some(seg_name),
                    Some(byte_offset),
                    reason,
                );
                emit_diagnostic(&*self.diagnostic_sink, "append_rollback_failed", &je);
                return Err(je);
            }

            let je: JournalError = JournalError::new(
                JournalErrorKind::WriteFailed,
                Some(seg_name),
                Some(byte_offset),
                format!("failed to write framed journal record (rolled back partial write): {write_err}"),
            );
            emit_diagnostic(&*self.diagnostic_sink, "append_record", &je);
            return Err(je);
        }

        seg.current_size = seg.current_size.saturating_add(frame_len_u64);

        Ok(JournalWriteReceipt {
            segment_name: seg.segment_name.clone(),
            byte_offset,
            bytes_written: frame_len_u64,
            rotated,
        })
    }

    fn sync(&self) -> Result<(), JournalError> {
        let mut state: MutexGuard<'_, WriterState> = self.writer.lock().map_err(|_| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::SyncFailed,
                None,
                None,
                "journal writer mutex poisoned during sync",
            );
            emit_diagnostic(&*self.diagnostic_sink, "sync", &je);
            je
        })?;

        if matches!(&*state, WriterState::PendingRotation { .. }) {
            complete_pending_rotation(&self.journal_dir, &mut state, &*self.diagnostic_sink)?;
        }

        match &*state {
            WriterState::Ready(seg) => seg.file.sync_all().map_err(|err| {
                let je: JournalError = JournalError::new(
                    JournalErrorKind::SyncFailed,
                    Some(seg.segment_name.clone()),
                    Some(seg.current_size),
                    format!("failed to sync journal segment: {err}"),
                );
                emit_diagnostic(&*self.diagnostic_sink, "sync", &je);
                je
            }),
            WriterState::Tainted { reason } => {
                let je: JournalError = JournalError::new(
                    JournalErrorKind::SyncFailed,
                    None,
                    None,
                    format!("journal writer is tainted: {reason}"),
                );
                emit_diagnostic(&*self.diagnostic_sink, "sync_tainted", &je);
                Err(je)
            }
            WriterState::PendingRotation { .. } => unreachable!(),
        }
    }
}

fn rotate_segment(
    journal_dir: &Path,
    writer_state: &mut WriterState,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    let (seq, seg_name, old_path, current_size): (u64, String, PathBuf, u64) = match writer_state {
        WriterState::Ready(seg) => {
            // 1. 現在の .open ファイルをディスクへ完全同期する。
            seg.file.sync_all().map_err(|err| {
                let je: JournalError = JournalError::new(
                    JournalErrorKind::RotationFailed,
                    Some(seg.segment_name.clone()),
                    Some(seg.current_size),
                    format!("failed to sync .open segment before rotation: {err}"),
                );
                emit_diagnostic(diagnostic_sink, "rotate_sync_old", &je);
                je
            })?;
            (seg.seq, seg.segment_name.clone(), seg.path.clone(), seg.current_size)
        }
        _ => return Ok(()),
    };

    // 2. .open -> .jsonl へ原子的にリネームする。
    let finalized_name: String = format_finalized_segment_name(seq);
    let finalized_path: PathBuf = journal_dir.join(&finalized_name);
    fs::rename(&old_path, &finalized_path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::RotationFailed,
            Some(seg_name.clone()),
            Some(current_size),
            format!("failed to rename {seg_name} to {finalized_name}: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "rotate_rename", &je);
        je
    })?;

    // リネーム完了時点で直ちに PendingRotation 状態へ遷移させ、以降で失敗しても旧 .open へ戻らない。
    *writer_state = WriterState::PendingRotation {
        finalized_seq: seq,
        rename_dir_synced: false,
    };

    complete_pending_rotation(journal_dir, writer_state, diagnostic_sink)
}

fn complete_pending_rotation(
    journal_dir: &Path,
    writer_state: &mut WriterState,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    let (finalized_seq, rename_dir_synced): (u64, bool) = match *writer_state {
        WriterState::PendingRotation {
            finalized_seq,
            rename_dir_synced,
        } => (finalized_seq, rename_dir_synced),
        _ => return Ok(()),
    };

    let finalized_name: String = format_finalized_segment_name(finalized_seq);
    if !rename_dir_synced {
        fsync_dir(journal_dir, &finalized_name, diagnostic_sink)?;
        *writer_state = WriterState::PendingRotation {
            finalized_seq,
            rename_dir_synced: true,
        };
    }

    let next_seq: u64 = finalized_seq.saturating_add(1);
    let next_name: String = format_open_segment_name(next_seq);
    let next_path: PathBuf = journal_dir.join(&next_name);

    // 前回の再開時に新 .open 作成後の fsync_dir だけ失敗していた場合は既存空ファイルを引き継ぐ。
    let next_seg: OpenSegment = if next_path.exists() {
        let existing: OpenSegment =
            open_existing_segment(next_seq, next_name.clone(), next_path, diagnostic_sink)?;
        fsync_dir(journal_dir, &next_name, diagnostic_sink)?;
        existing
    } else {
        create_new_segment(journal_dir, next_seq, diagnostic_sink)?
    };

    *writer_state = WriterState::Ready(next_seg);
    Ok(())
}

fn acquire_directory_lock(
    dir_path: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<DirectoryLockGuard, JournalError> {
    let canonical_dir: PathBuf = fs::canonicalize(dir_path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(dir_path.display().to_string()),
            None,
            format!("failed to canonicalize journal directory: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "canonicalize_dir", &je);
        je
    })?;

    // 1. 同一プロセス内の二重オープンを即座に拒否する。
    {
        let mut dirs: MutexGuard<'_, HashSet<PathBuf>> = active_journal_dirs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if dirs.contains(&canonical_dir) {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(canonical_dir.display().to_string()),
                None,
                "journal directory is already open by another FileJournalSink in this process",
            );
            emit_diagnostic(diagnostic_sink, "lock_dir_in_process", &je);
            return Err(je);
        }
        dirs.insert(canonical_dir.clone());
    }

    // 2. OS レベルの非ブロッキング排他ファイルロック（.writer.lock）を取得する。
    let lock_path: PathBuf = canonical_dir.join(".writer.lock");
    let mut opts: OpenOptions = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    opts.mode(0o600);

    let lock_file: File = match opts.open(&lock_path) {
        Ok(f) => f,
        Err(err) => {
            active_journal_dirs()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&canonical_dir);
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(lock_path.display().to_string()),
                None,
                format!("failed to open journal directory lock file: {err}"),
            );
            emit_diagnostic(diagnostic_sink, "open_lock_file", &je);
            return Err(je);
        }
    };

    if let Err(err) = lock_file.try_lock() {
        active_journal_dirs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&canonical_dir);
        let je: JournalError = JournalError::new(
            JournalErrorKind::Io,
            Some(lock_path.display().to_string()),
            None,
            format!("journal directory is already locked by another writer process: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "try_lock_file", &je);
        return Err(je);
    }

    let _ = enforce_file_mode_0600(&lock_path, ".writer.lock", diagnostic_sink);

    Ok(DirectoryLockGuard {
        canonical_dir,
        _lock_file: lock_file,
    })
}

fn parent_dir_for_fsync(path: &Path) -> Option<&Path> {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => Some(p),
        // 単一階層の相対パス（例: "journal"）では parent() が空パス "" を返すため "." を同期する。
        Some(_) => Some(Path::new(".")),
        // ルートディレクトリ "/" など親を持たないパスのみスキップする。
        None => None,
    }
}

fn create_dir_all_durable(
    target_dir: &Path,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    let mut missing: Vec<PathBuf> = Vec::new();
    let mut cur: Option<&Path> = Some(target_dir);
    let mut first_existing: Option<PathBuf> = None;
    while let Some(p) = cur {
        if p.as_os_str().is_empty() {
            break;
        }
        if p.exists() {
            first_existing = Some(p.to_path_buf());
            break;
        }
        missing.push(p.to_path_buf());
        cur = p.parent();
    }
    missing.reverse();

    // 前回の作成直後に親ディレクトリ fsync が失敗／クラッシュしていた再試行経路でも
    // 耐久化を漏らさないよう、最下位の既存ディレクトリの親エントリを必ず同期する。
    if let Some(ref existing) = first_existing {
        if let Some(parent_dir) = parent_dir_for_fsync(existing) {
            let existing_label: String = existing.display().to_string();
            fsync_dir(parent_dir, &existing_label, diagnostic_sink)?;
        }
    }

    for dir in missing {
        let mut builder: DirBuilder = DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&dir).map_err(|err| {
            let je: JournalError = JournalError::new(
                JournalErrorKind::Io,
                Some(dir.display().to_string()),
                None,
                format!("failed to create journal directory: {err}"),
            );
            emit_diagnostic(diagnostic_sink, "create_dir", &je);
            je
        })?;
        enforce_dir_mode_0700(&dir, diagnostic_sink)?;

        // 新規作成したディレクトリの親エントリを fsync して電源断でもパスが消失しないようにする。
        if let Some(parent_dir) = parent_dir_for_fsync(&dir) {
            let dir_label: String = dir.display().to_string();
            fsync_dir(parent_dir, &dir_label, diagnostic_sink)?;
        }
    }

    Ok(())
}

fn validate_open_segment_frames(segment_name: &str, path: &Path) -> Result<(), JournalError> {
    let bytes: Vec<u8> = fs::read(path).map_err(|err| {
        JournalError::new(
            JournalErrorKind::Io,
            Some(segment_name.to_string()),
            None,
            format!("failed to read existing .open segment for validation: {err}"),
        )
    })?;

    let mut offset: usize = 0;
    while offset < bytes.len() {
        match decode_next_frame(segment_name, &bytes, offset)? {
            Some(frame) => {
                EventEnvelope::from_json_bytes(&frame.payload_utf8_json).map_err(|err| {
                    JournalError::new(
                        JournalErrorKind::CorruptionDetected,
                        Some(segment_name.to_string()),
                        Some(frame.byte_offset),
                        format!("invalid EventEnvelope JSON in existing .open segment: {err}"),
                    )
                })?;
                offset = frame.next_offset;
            }
            None => break,
        }
    }
    Ok(())
}

fn quarantine_unclean_segment(
    journal_dir: &Path,
    seq: u64,
    seg_name: &str,
    open_path: &Path,
    corrupt_err: &JournalError,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    let unclean_name: String = format_unclean_segment_name(seq);
    let unclean_path: PathBuf = journal_dir.join(&unclean_name);

    fs::rename(open_path, &unclean_path).map_err(|err| {
        let je: JournalError = JournalError::new(
            JournalErrorKind::RotationFailed,
            Some(seg_name.to_string()),
            corrupt_err.byte_offset,
            format!("failed to quarantine unclean segment {seg_name} to {unclean_name}: {err}"),
        );
        emit_diagnostic(diagnostic_sink, "quarantine_unclean_rename", &je);
        je
    })?;

    fsync_dir(journal_dir, &unclean_name, diagnostic_sink)?;

    let notice: JournalError = JournalError::new(
        JournalErrorKind::CorruptionDetected,
        Some(unclean_name),
        corrupt_err.byte_offset,
        format!(
            "quarantined unclean .open segment without modification for audit/recovery batch: {}",
            corrupt_err.message
        ),
    );
    emit_diagnostic(diagnostic_sink, "quarantined_unclean_open_segment", &notice);
    Ok(())
}

fn open_existing_segment(
    seq: u64,
    segment_name: String,
    path: PathBuf,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<OpenSegment, JournalError> {
    let mut opts: OpenOptions = OpenOptions::new();
    opts.create(false).read(true).write(true);
    let mut file: File = opts.open(&path).map_err(|err| {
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

    let current_size: u64 = file.seek(SeekFrom::End(0)).map_err(|err| {
        JournalError::new(
            JournalErrorKind::Io,
            Some(segment_name.clone()),
            None,
            format!("failed to seek existing journal segment: {err}"),
        )
    })?;

    Ok(OpenSegment {
        seq,
        segment_name,
        path,
        file,
        current_size,
    })
}

fn create_new_segment(
    journal_dir: &Path,
    seq: u64,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<OpenSegment, JournalError> {
    let segment_name: String = format_open_segment_name(seq);
    let path: PathBuf = journal_dir.join(&segment_name);

    let mut opts: OpenOptions = OpenOptions::new();
    opts.create_new(true).read(true).write(true);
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

    Ok(OpenSegment {
        seq,
        segment_name,
        path,
        file,
        current_size: 0,
    })
}

#[cfg(test)]
#[derive(Default)]
struct FsyncDirTestHook {
    recorded_calls: Vec<(PathBuf, String)>,
    fail_when_label_ends_with: Option<String>,
}

#[cfg(test)]
std::thread_local! {
    static FSYNC_DIR_TEST_HOOK: std::cell::RefCell<FsyncDirTestHook> =
        std::cell::RefCell::new(FsyncDirTestHook::default());
}

fn fsync_dir(
    dir_path: &Path,
    segment_name: &str,
    diagnostic_sink: &dyn JournalDiagnosticSink,
) -> Result<(), JournalError> {
    #[cfg(test)]
    {
        let should_fail: bool = FSYNC_DIR_TEST_HOOK.with(|cell| {
            let mut hook = cell.borrow_mut();
            hook.recorded_calls
                .push((dir_path.to_path_buf(), segment_name.to_string()));
            if let Some(ref suffix) = hook.fail_when_label_ends_with {
                if segment_name.ends_with(suffix.as_str()) {
                    hook.fail_when_label_ends_with = None;
                    return true;
                }
            }
            false
        });
        if should_fail {
            let je: JournalError = JournalError::new(
                JournalErrorKind::SyncFailed,
                Some(segment_name.to_string()),
                None,
                "injected fsync_dir failure",
            );
            emit_diagnostic(diagnostic_sink, "fsync_dir", &je);
            return Err(je);
        }
    }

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
        parse_segment_filename, FileJournalSink, InMemoryDiagnosticSink, SegmentKind,
    };
    use crate::clock::JstDateTime;
    use crate::error::{JournalError, JournalErrorKind};
    use crate::logging::context::LogContext;
    use crate::logging::event::{EventEnvelope, LogEvent, OperationStartedPayload};
    use crate::logging::journal::{JournalSink, JournalWriteReceipt};
    use std::fs;
    use std::sync::Arc;
    use tempfile::TempDir;

    /// セグメントファイル名パーサが .open/.jsonl/.unclean（6〜7桁）を受理し、不正・無関係名を拒否すること
    #[test]
    fn parses_valid_segment_filenames_and_rejects_invalid_or_unrelated_names() {
        assert_eq!(
            parse_segment_filename("recovery-000001.open"),
            Some((1, SegmentKind::Open))
        );
        assert_eq!(
            parse_segment_filename("recovery-999999.jsonl"),
            Some((999_999, SegmentKind::Finalized))
        );
        assert_eq!(
            parse_segment_filename("recovery-000003.unclean"),
            Some((3, SegmentKind::Unclean))
        );
        assert_eq!(
            parse_segment_filename("recovery-1000000.open"),
            Some((1_000_000, SegmentKind::Open))
        );

        assert_eq!(parse_segment_filename("recovery-000000.open"), None);
        assert_eq!(parse_segment_filename("recovery-00001.open"), None);
        assert_eq!(parse_segment_filename("recovery-0100000.open"), None);
        assert_eq!(parse_segment_filename(".writer.lock"), None);
        assert_eq!(parse_segment_filename(".DS_Store"), None);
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

    /// 同一ディレクトリへの二重オープンが排他ロックで拒否され、クローズ後は再オープンできること
    #[test]
    fn rejects_duplicate_open_on_same_directory_until_dropped() {
        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

        {
            let _first: FileJournalSink =
                FileJournalSink::open_with_options(temp_dir.path(), 4096, diag.clone())
                    .expect("first open succeeds");
            let second_err: JournalError =
                match FileJournalSink::open_with_options(temp_dir.path(), 4096, diag.clone()) {
                    Ok(_) => panic!("second open on same directory must fail"),
                    Err(e) => e,
                };
            assert_eq!(second_err.kind, JournalErrorKind::Io);
            assert!(second_err.message.contains("already open"));
        }

        // 先行シンクが Drop されれば再オープンできる。
        let _reopened: FileJournalSink =
            FileJournalSink::open_with_options(temp_dir.path(), 4096, diag)
                .expect("reopen after drop must succeed");
    }

    /// PendingRotation 状態から次回 append_record で新 .open セグメント作成を再開し安全に追記できること
    #[test]
    fn resumes_pending_rotation_on_next_append_without_writing_to_finalized_segment() {
        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
        let sink: FileJournalSink =
            FileJournalSink::open_with_options(temp_dir.path(), 4096, diag).expect("open");

        // recovery-000001.open -> recovery-000001.jsonl へ rename 済みだが次セグメント未作成の中間状態を再現。
        fs::rename(
            temp_dir.path().join("recovery-000001.open"),
            temp_dir.path().join("recovery-000001.jsonl"),
        )
        .unwrap();
        sink.force_pending_rotation_for_test(1, false);

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 14, 23, 0, 0, 0).unwrap();
        let env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "ResumedRotation".to_string(),
            }),
        );
        let receipt: JournalWriteReceipt = sink
            .append_and_sync(&env.to_json_bytes().unwrap())
            .expect("must resume pending rotation and append");
        assert!(receipt.rotated);
        assert_eq!(receipt.segment_name, "recovery-000002.open");
        assert_eq!(receipt.byte_offset, 0);
        assert!(temp_dir.path().join("recovery-000002.open").exists());
    }

    /// 部分書込失敗時に set_len 巻き戻しが行われ、一時障害解除後の追記を JournalReader で完全に読み戻せること（#4）
    #[test]
    fn rolls_back_partial_write_and_recovers_cleanly_on_subsequent_append() {
        use crate::logging::journal::{JournalReader, JournalRecord};
        use std::sync::atomic::Ordering;

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
        let sink: FileJournalSink =
            FileJournalSink::open_with_options(temp_dir.path(), 4096, diag.clone()).expect("open");

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 14, 23, 5, 0, 0).unwrap();
        let env1: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "BeforePartialWrite".to_string(),
            }),
        );
        let env_fail: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "PartialWriteTarget".to_string(),
            }),
        );
        let env2: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "AfterRecovery".to_string(),
            }),
        );

        let r1: JournalWriteReceipt = sink
            .append_and_sync(&env1.to_json_bytes().unwrap())
            .expect("first append");
        let size_after_first: u64 = sink.active_segment_size();

        // 2 回目の追記で部分書込障害を注入 -> 開始位置へ自動ロールバックされること。
        sink.inject_partial_write_once.store(true, Ordering::Release);
        let err: JournalError = sink
            .append_and_sync(&env_fail.to_json_bytes().unwrap())
            .expect_err("partial write must fail");
        assert_eq!(err.kind, JournalErrorKind::WriteFailed);
        assert_eq!(err.byte_offset, Some(size_after_first));
        assert_eq!(sink.active_segment_size(), size_after_first);
        let disk_len: u64 = fs::metadata(temp_dir.path().join(&r1.segment_name))
            .unwrap()
            .len();
        assert_eq!(
            disk_len, size_after_first,
            "partial fragment must be truncated back to pre-write offset"
        );

        // 一時障害解除後の 3 回目追記が成功し、JournalReader で 1 件目と 3 件目のみ完全に読み戻せること。
        let r2: JournalWriteReceipt = sink
            .append_and_sync(&env2.to_json_bytes().unwrap())
            .expect("append after rollback must succeed");
        assert_eq!(r2.byte_offset, size_after_first);

        let records: Vec<JournalRecord> = JournalReader::new(temp_dir.path())
            .read_all_strict()
            .expect("journal must remain completely clean after partial-write rollback");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].envelope, env1);
        assert_eq!(records[1].envelope, env2);
    }

    /// 部分書込の巻き戻し自体にも失敗した場合は Tainted 状態へ遷移し、以後の追記と sync を拒否すること（#4）
    #[test]
    fn enters_tainted_state_when_partial_write_rollback_fails() {
        use std::sync::atomic::Ordering;

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
        let sink: FileJournalSink =
            FileJournalSink::open_with_options(temp_dir.path(), 4096, diag).expect("open");

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 14, 23, 6, 0, 0).unwrap();
        let env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "TaintTrigger".to_string(),
            }),
        );
        let payload: Vec<u8> = env.to_json_bytes().unwrap();

        sink.inject_partial_write_once.store(true, Ordering::Release);
        sink.inject_rollback_fail_once.store(true, Ordering::Release);
        let err1: JournalError = sink
            .append_record(&payload)
            .expect_err("rollback failure must fail");
        assert_eq!(err1.kind, JournalErrorKind::WriteFailed);
        assert_eq!(sink.active_segment_name(), "<tainted>");

        let err2: JournalError = sink
            .append_record(&payload)
            .expect_err("tainted writer must reject subsequent appends");
        assert_eq!(err2.kind, JournalErrorKind::WriteFailed);
        assert!(err2.message.contains("tainted"));

        let err3: JournalError = sink
            .sync()
            .expect_err("tainted writer must reject subsequent syncs");
        assert_eq!(err3.kind, JournalErrorKind::SyncFailed);
        assert!(err3.message.contains("tainted"));
    }

    /// 新規作成時の親ディレクトリ fsync 失敗後に再オープンしても、既存ディレクトリの親 fsync が確実に実行されること（#2）
    #[test]
    fn resyncs_parent_directory_when_reopening_after_initial_parent_fsync_failure() {
        use super::{FsyncDirTestHook, FSYNC_DIR_TEST_HOOK};
        use crate::logging::journal::{JournalReader, JournalRecord};

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let nested_dir: std::path::PathBuf = temp_dir.path().join("nested_a").join("nested_b");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

        // 1 回目のオープンで nested_a 作成直後の親（temp_dir）fsync を失敗させる。
        FSYNC_DIR_TEST_HOOK.with(|cell| {
            *cell.borrow_mut() = FsyncDirTestHook {
                recorded_calls: Vec::new(),
                fail_when_label_ends_with: Some("nested_a".to_string()),
            };
        });
        let first_err: JournalError =
            match FileJournalSink::open_with_options(&nested_dir, 4096, diag.clone()) {
                Ok(_) => panic!("initial parent fsync failure must fail open"),
                Err(e) => e,
            };
        assert_eq!(first_err.kind, JournalErrorKind::SyncFailed);
        assert!(temp_dir.path().join("nested_a").exists());
        assert!(!nested_dir.exists());

        // 2 回目のオープンでは nested_a が既に存在するが、その親 temp_dir の fsync も再実行されること。
        FSYNC_DIR_TEST_HOOK.with(|cell| {
            *cell.borrow_mut() = FsyncDirTestHook::default();
        });
        let sink: FileJournalSink =
            FileJournalSink::open_with_options(&nested_dir, 4096, diag).expect("reopen must succeed");
        let calls: Vec<(std::path::PathBuf, String)> =
            FSYNC_DIR_TEST_HOOK.with(|cell| cell.borrow().recorded_calls.clone());
        assert!(
            calls
                .iter()
                .any(|(dir, label)| dir == temp_dir.path() && label.ends_with("nested_a")),
            "reopen must resync parent of pre-existing nested_a, calls={calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|(dir, label)| dir == &temp_dir.path().join("nested_a")
                    && label.ends_with("nested_b")),
            "reopen must sync parent of newly created nested_b, calls={calls:?}"
        );

        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 16, 19, 0, 0, 0).unwrap();
        let env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "AfterParentFsyncRetry".to_string(),
            }),
        );
        sink.append_and_sync(&env.to_json_bytes().unwrap())
            .expect("append after retry");
        let records: Vec<JournalRecord> = JournalReader::new(&nested_dir)
            .read_all_strict()
            .expect("clean journal");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].envelope, env);
    }

    /// ローテーションで新 .open 作成直後の fsync_dir が失敗しても PendingRotation から再開し正常に追記できること（#5）
    #[test]
    fn resumes_rotation_after_injected_fsync_dir_failure_on_new_open_segment() {
        use super::{FsyncDirTestHook, FSYNC_DIR_TEST_HOOK};
        use crate::logging::journal::{JournalReader, JournalRecord};

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 16, 19, 5, 0, 0).unwrap();

        let env1: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "Seg1Record".to_string(),
            }),
        );
        let env2: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "Seg2Record".to_string(),
            }),
        );

        // 1 件目で閾値近くに到達し、2 件目で確実にローテーションするサイズを設定する。
        let p1: Vec<u8> = env1.to_json_bytes().unwrap();
        let p2: Vec<u8> = env2.to_json_bytes().unwrap();
        let threshold: u64 = (p1.len() + 80) as u64;

        let sink: FileJournalSink =
            FileJournalSink::open_with_options(temp_dir.path(), threshold, diag).expect("open");
        sink.append_and_sync(&p1).expect("first record");

        // ローテーションで recovery-000002.open を新規作成した直後の fsync_dir だけ失敗させる。
        FSYNC_DIR_TEST_HOOK.with(|cell| {
            *cell.borrow_mut() = FsyncDirTestHook {
                recorded_calls: Vec::new(),
                fail_when_label_ends_with: Some("recovery-000002.open".to_string()),
            };
        });
        let rot_err: JournalError = sink
            .append_and_sync(&p2)
            .expect_err("injected fsync_dir failure on new .open must fail");
        assert_eq!(rot_err.kind, JournalErrorKind::SyncFailed);
        assert!(temp_dir.path().join("recovery-000001.jsonl").exists());
        assert!(temp_dir.path().join("recovery-000002.open").exists());

        // 障害解除後の再試行で既存の空 recovery-000002.open を引き継ぎ、fsync_dir と追記・読戻しが成功すること。
        FSYNC_DIR_TEST_HOOK.with(|cell| {
            *cell.borrow_mut() = FsyncDirTestHook::default();
        });
        let receipt: JournalWriteReceipt = sink
            .append_and_sync(&p2)
            .expect("retry must resume pending rotation cleanly");
        assert!(receipt.rotated);
        assert_eq!(receipt.segment_name, "recovery-000002.open");
        assert_eq!(receipt.byte_offset, 0);

        let retry_calls: Vec<(std::path::PathBuf, String)> =
            FSYNC_DIR_TEST_HOOK.with(|cell| cell.borrow().recorded_calls.clone());
        assert!(
            retry_calls
                .iter()
                .any(|(dir, label)| dir == temp_dir.path() && label == "recovery-000002.open"),
            "rotation retry must call fsync_dir for recovery-000002.open, calls={retry_calls:?}"
        );

        let records: Vec<JournalRecord> = JournalReader::new(temp_dir.path())
            .read_all_strict()
            .expect("clean journal across rotated segments");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].envelope, env1);
        assert_eq!(records[1].envelope, env2);
    }

    /// 既存 .open の検証で Io エラー（読取不可等）が発生した場合は .unclean へ隔離せずオープン失敗にすること（#6別件）
    #[cfg(unix)]
    #[test]
    fn fails_open_without_quarantining_when_existing_open_segment_has_io_error() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir: TempDir = TempDir::new().expect("temp dir");
        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
        let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 16, 19, 10, 0, 0).unwrap();
        let env: EventEnvelope = EventEnvelope::new(
            ts,
            LogContext::empty(),
            LogEvent::OperationStarted(OperationStartedPayload {
                operation_name: "UnreadableOpen".to_string(),
            }),
        );

        {
            let sink: FileJournalSink =
                FileJournalSink::open_with_options(temp_dir.path(), 4096, diag.clone())
                    .expect("open");
            sink.append_and_sync(&env.to_json_bytes().unwrap())
                .expect("write");
        }

        let open_path: std::path::PathBuf = temp_dir.path().join("recovery-000001.open");
        fs::set_permissions(&open_path, fs::Permissions::from_mode(0o000)).unwrap();

        // root 実行環境では chmod 000 でも読める場合があるため、実際に読取失敗する場合のみ検証する。
        let actually_unreadable: bool = fs::read(&open_path).is_err();
        if actually_unreadable {
            let err: JournalError =
                match FileJournalSink::open_with_options(temp_dir.path(), 4096, diag) {
                    Ok(_) => panic!("Io error on existing .open must fail open"),
                    Err(e) => e,
                };
            assert_eq!(err.kind, JournalErrorKind::Io);
            assert!(
                open_path.exists(),
                "unreadable .open must NOT be quarantined as .unclean"
            );
            assert!(!temp_dir.path().join("recovery-000001.unclean").exists());
            assert!(!temp_dir.path().join("recovery-000002.open").exists());
        }

        // 後片付けのため権限を戻す。
        fs::set_permissions(&open_path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    /// 単一階層の相対パス（例: "journal"）でも親 "." の fsync 失敗後の再オープン時に "." が再同期されること（#2）
    #[test]
    fn resyncs_dot_parent_for_single_segment_relative_path_on_retry() {
        use super::{parent_dir_for_fsync, FsyncDirTestHook, FSYNC_DIR_TEST_HOOK};
        use std::path::{Path, PathBuf};

        assert_eq!(parent_dir_for_fsync(Path::new("journal")), Some(Path::new(".")));
        assert_eq!(
            parent_dir_for_fsync(Path::new("a/b")),
            Some(Path::new("a"))
        );
        assert_eq!(parent_dir_for_fsync(Path::new("/")), None);

        // 他テストのカレントディレクトリに影響を与えないよう、Drop 掃除付きの一意な単一階層相対パスで実検証する。
        struct RelativeDirCleanup(PathBuf);
        impl Drop for RelativeDirCleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let unique_rel_name: String = format!(
            ".v2_core_rel_fsync_test_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );
        let rel_path: PathBuf = PathBuf::from(&unique_rel_name);
        let _cleanup: RelativeDirCleanup = RelativeDirCleanup(rel_path.clone());

        let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

        // 1 回目: 単一階層相対ディレクトリ作成直後の親 "." の fsync を失敗させる。
        FSYNC_DIR_TEST_HOOK.with(|cell| {
            *cell.borrow_mut() = FsyncDirTestHook {
                recorded_calls: Vec::new(),
                fail_when_label_ends_with: Some(unique_rel_name.clone()),
            };
        });
        let first_err: JournalError =
            match FileJournalSink::open_with_options(&rel_path, 4096, diag.clone()) {
                Ok(_) => panic!("initial parent fsync failure on relative path must fail"),
                Err(e) => e,
            };
        assert_eq!(first_err.kind, JournalErrorKind::SyncFailed);
        assert!(rel_path.exists());

        // 2 回目: 既存ディレクトリ扱いになっても親 "." の fsync_dir が必ず再実行されて成功すること。
        FSYNC_DIR_TEST_HOOK.with(|cell| {
            *cell.borrow_mut() = FsyncDirTestHook::default();
        });
        let sink: FileJournalSink =
            FileJournalSink::open_with_options(&rel_path, 4096, diag)
                .expect("reopen of single-segment relative path must succeed");
        let calls: Vec<(PathBuf, String)> =
            FSYNC_DIR_TEST_HOOK.with(|cell| cell.borrow().recorded_calls.clone());
        assert!(
            calls
                .iter()
                .any(|(dir, label)| dir == Path::new(".") && label == &unique_rel_name),
            "reopen of single-segment relative path must resync '.', calls={calls:?}"
        );
        drop(sink);
    }
}
