//! T-08: 実ファイル版 `FileJournalSink` / `JournalReader` のフレーミング・ローテーション・権限・破損検出テスト。
//!
//! 検証対象:
//! - `<byte_len_dec> <sha256_hex> <utf8_json>\n` の実ファイル追記・再オープン継続・厳格復元。
//! - Unix パーミッション（ディレクトリ `0700`・ファイル `0600`）の強制。
//! - サイズ上限境界でのローテーション（`.open` → `.jsonl`、レコード途中分割なし、単一巨大レコード許容）。
//! - 1 バイト改ざん・末尾途中切断の検出（ファイル名・開始バイトオフセット・原因レポート）。
//! - マルチスレッド並行書き込みにおける単一 Writer 直列化（レコード混線ゼロ）。

use serde_json::json;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use tempfile::TempDir;
use v2_core::clock::JstDateTime;
use v2_core::domain::id::{OperationId, RequestId};
use v2_core::error::{JournalError, JournalErrorKind};
use v2_core::logging::event::{EventEnvelope, LogEvent, OperationAcceptedPayload};
use v2_core::logging::journal::{
    FileJournalSink, InMemoryDiagnosticSink, JournalReadReport, JournalReader, JournalRecord,
    JournalSink, JournalWriteReceipt,
};
use v2_core::logging::LogContext;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn sample_envelope(seq_label: usize) -> EventEnvelope {
    let ts: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 13, 11, 0, 0, 0).unwrap();
    let ctx: LogContext = LogContext::empty()
        .with_request_id(RequestId::new_v4())
        .with_operation_id(OperationId::new_v4());
    EventEnvelope::new(
        ts,
        ctx,
        LogEvent::OperationAccepted(OperationAcceptedPayload {
            operation_name: format!("TestOp-{seq_label}"),
            fingerprint_version: Some(1),
            command_fingerprint: Some(format!("{seq_label:064x}")),
            normalized_command: json!({"seq": seq_label, "note": "純粋はちみつ"}),
        }),
    )
}

/// [T-08] FileJournalSink が Unix 0700/0600 権限を強制し、再オープン後も同一 .open へ継続追記して完全復元できること
#[test]
fn file_journal_sink_enforces_unix_permissions_and_reopens_active_segment() {
    let temp_dir: TempDir = TempDir::new().expect("temp dir");
    let journal_dir: PathBuf = temp_dir.path().join("recovery_journal");

    let env1: EventEnvelope = sample_envelope(1);
    let env2: EventEnvelope = sample_envelope(2);

    {
        let sink: FileJournalSink =
            FileJournalSink::open_default(&journal_dir).expect("open default journal");
        assert_eq!(sink.active_segment_name(), "recovery-000001.open");

        #[cfg(unix)]
        {
            let dir_mode: u32 = fs::metadata(&journal_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700, "journal directory must have 0700 mode");

            let file_path: PathBuf = journal_dir.join("recovery-000001.open");
            let file_mode: u32 = fs::metadata(&file_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600, "journal segment file must have 0600 mode");
        }

        let bytes1: Vec<u8> = env1.to_json_bytes().expect("serialize env1");
        let r1: JournalWriteReceipt = sink.append_and_sync(&bytes1).expect("append env1");
        assert_eq!(r1.segment_name, "recovery-000001.open");
        assert_eq!(r1.byte_offset, 0);
        assert!(!r1.rotated);
    }

    // 再オープン時は既存の recovery-000001.open を引き継いで末尾へ追記する。
    {
        let reopened: FileJournalSink =
            FileJournalSink::open_default(&journal_dir).expect("reopen journal");
        assert_eq!(reopened.active_segment_name(), "recovery-000001.open");
        assert!(reopened.active_segment_size() > 0);

        let bytes2: Vec<u8> = env2.to_json_bytes().expect("serialize env2");
        let r2: JournalWriteReceipt = reopened.append_and_sync(&bytes2).expect("append env2");
        assert_eq!(r2.segment_name, "recovery-000001.open");
        assert!(r2.byte_offset > 0);
        assert!(!r2.rotated);
    }

    let reader: JournalReader = JournalReader::new(&journal_dir);
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("strict read must succeed");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].envelope, env1);
    assert_eq!(records[1].envelope, env2);
}

/// [T-08] サイズ上限境界で .open -> .jsonl へローテーションし、レコード途中分割なしに全セグメントを復元できること
#[test]
fn file_journal_sink_rotates_without_splitting_records_at_threshold_boundary() {
    let temp_dir: TempDir = TempDir::new().expect("temp dir");
    let journal_dir: PathBuf = temp_dir.path().join("rotated_journal");
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

    // 1 レコードあたり約 450〜550 バイトなので、上限 600 バイトにすると 1 件超えるたびにローテーションが発生する。
    let threshold_bytes: u64 = 600;
    let sink: FileJournalSink =
        FileJournalSink::open_with_options(&journal_dir, threshold_bytes, diag)
            .expect("open journal with small threshold");

    let mut expected_envelopes: Vec<EventEnvelope> = Vec::new();
    let mut rotation_count: usize = 0;

    for i in 1..=5 {
        let env: EventEnvelope = sample_envelope(i);
        let bytes: Vec<u8> = env.to_json_bytes().expect("serialize");
        let receipt: JournalWriteReceipt = sink.append_and_sync(&bytes).expect("append_and_sync");
        if receipt.rotated {
            rotation_count += 1;
            assert_eq!(
                receipt.byte_offset, 0,
                "first record after rotation must start at offset 0"
            );
        }
        expected_envelopes.push(env);
    }

    assert!(
        rotation_count >= 2,
        "expected multiple rotations, got {rotation_count}"
    );
    assert!(journal_dir.join("recovery-000001.jsonl").exists());
    assert!(journal_dir.join(sink.active_segment_name()).exists());

    // 単一レコードがしきい値を超える場合でも分割せず空セグメントへ丸ごと書き込めること。
    let huge_env: EventEnvelope = EventEnvelope::new(
        JstDateTime::from_ymd_hms_millis(2026, 12, 13, 11, 5, 0, 0).unwrap(),
        LogContext::empty(),
        LogEvent::OperationAccepted(OperationAcceptedPayload {
            operation_name: "OversizedSingleRecord".to_string(),
            fingerprint_version: Some(1),
            command_fingerprint: None,
            normalized_command: json!({"blob": "あ".repeat(400)}),
        }),
    );
    let huge_bytes: Vec<u8> = huge_env.to_json_bytes().unwrap();
    assert!(huge_bytes.len() as u64 > threshold_bytes);
    let huge_receipt: JournalWriteReceipt =
        sink.append_and_sync(&huge_bytes).expect("write oversized single record");
    assert!(huge_receipt.rotated);
    assert_eq!(huge_receipt.byte_offset, 0);
    expected_envelopes.push(huge_env);

    let reader: JournalReader = JournalReader::new(&journal_dir);
    let records: Vec<JournalRecord> = reader.read_all_strict().expect("read rotated journal");
    assert_eq!(records.len(), expected_envelopes.len());
    for (rec, exp) in records.iter().zip(expected_envelopes.iter()) {
        assert_eq!(&rec.envelope, exp);
    }
}

/// [T-08] 1 バイト改ざんおよび末尾途中切断をファイル名・開始オフセット・原因付きで確実に検出すること
#[test]
fn journal_reader_detects_single_byte_tampering_and_truncated_tail_with_location() {
    let temp_dir: TempDir = TempDir::new().expect("temp dir");
    let journal_dir: PathBuf = temp_dir.path().join("corrupt_journal");

    let sink: FileJournalSink = FileJournalSink::open_default(&journal_dir).expect("open journal");
    let r1: JournalWriteReceipt = sink
        .append_and_sync(&sample_envelope(1).to_json_bytes().unwrap())
        .unwrap();
    let r2: JournalWriteReceipt = sink
        .append_and_sync(&sample_envelope(2).to_json_bytes().unwrap())
        .unwrap();
    assert_eq!(r1.byte_offset, 0);
    assert!(r2.byte_offset > 0);
    drop(sink);

    let seg_path: PathBuf = journal_dir.join("recovery-000001.open");
    let orig_len: u64 = fs::metadata(&seg_path).unwrap().len();

    // 1. 末尾途中切断（改行なし断片を末尾へ追記）を検出する。
    {
        let mut f: fs::File = OpenOptions::new().append(true).open(&seg_path).unwrap();
        f.write_all(b"99 0123456789abcdef {\"partial\":true").unwrap();
        f.sync_all().unwrap();
    }

    let reader: JournalReader = JournalReader::new(&journal_dir);
    let trunc_report: JournalReadReport = reader.inspect_all().expect("inspect truncated");
    assert_eq!(trunc_report.records.len(), 2);
    assert_eq!(trunc_report.corruptions.len(), 1);
    assert_eq!(
        trunc_report.corruptions[0].segment_name,
        "recovery-000001.open"
    );
    assert_eq!(trunc_report.corruptions[0].byte_offset, Some(orig_len));
    assert!(trunc_report.corruptions[0].reason.contains("truncated"));

    let strict_trunc_err: JournalError = reader
        .read_all_strict()
        .expect_err("strict read must fail on truncated tail");
    assert_eq!(strict_trunc_err.kind, JournalErrorKind::CorruptionDetected);
    assert_eq!(strict_trunc_err.byte_offset, Some(orig_len));

    // 2. 末尾断片を取り除いたうえで、2 件目のレコード内部を 1 バイト改ざんし、正確なオフセット検出を確認する。
    let mut raw: Vec<u8> = fs::read(&seg_path).unwrap();
    raw.truncate(orig_len as usize);
    let tamper_pos: usize = (r2.byte_offset as usize) + (r2.bytes_written as usize) - 5;
    raw[tamper_pos] = if raw[tamper_pos] == b'a' { b'b' } else { b'a' };
    fs::write(&seg_path, &raw).unwrap();

    let tamper_report: JournalReadReport = reader.inspect_all().expect("inspect tampered");
    assert_eq!(tamper_report.records.len(), 1);
    assert_eq!(tamper_report.corruptions.len(), 1);
    assert_eq!(
        tamper_report.corruptions[0].segment_name,
        "recovery-000001.open"
    );
    assert_eq!(
        tamper_report.corruptions[0].byte_offset,
        Some(r2.byte_offset)
    );
    assert!(tamper_report.corruptions[0].reason.contains("checksum mismatch"));
}

/// [T-08] 複数スレッドからの並行追記＋ローテーションでも単一 Writer 直列化により破損ゼロで全件読込できること
#[test]
fn file_journal_sink_serializes_concurrent_writers_without_corruption() {
    let temp_dir: TempDir = TempDir::new().expect("temp dir");
    let journal_dir: PathBuf = temp_dir.path().join("concurrent_journal");
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());

    let sink: Arc<FileJournalSink> = Arc::new(
        FileJournalSink::open_with_options(&journal_dir, 1_500, diag)
            .expect("open concurrent journal"),
    );

    let mut handles: Vec<thread::JoinHandle<()>> = Vec::new();
    for worker_id in 0..8usize {
        let sink_clone: Arc<FileJournalSink> = Arc::clone(&sink);
        let handle: thread::JoinHandle<()> = thread::spawn(move || {
            for item in 0..5usize {
                let env: EventEnvelope = sample_envelope(worker_id * 100 + item);
                let bytes: Vec<u8> = env.to_json_bytes().expect("serialize");
                sink_clone
                    .append_and_sync(&bytes)
                    .expect("concurrent append_and_sync");
            }
        });
        handles.push(handle);
    }

    for handle in handles {
        handle.join().expect("worker thread must not panic");
    }

    let reader: JournalReader = JournalReader::new(&journal_dir);
    let records: Vec<JournalRecord> = reader
        .read_all_strict()
        .expect("concurrent journal must have zero corruption");
    assert_eq!(records.len(), 40);

    // 40 件の期待ラベル（worker_id * 100 + item）が欠落・重複なく 1 回ずつ出現することを検証する（#19）。
    let mut expected_seqs: BTreeSet<u64> = BTreeSet::new();
    for worker_id in 0..8usize {
        for item in 0..5usize {
            expected_seqs.insert((worker_id * 100 + item) as u64);
        }
    }
    let mut observed_seqs: BTreeSet<u64> = BTreeSet::new();
    for rec in &records {
        match &rec.envelope.body {
            LogEvent::OperationAccepted(payload) => {
                let seq_val: u64 = payload.normalized_command["seq"]
                    .as_u64()
                    .expect("seq must be u64");
                let inserted: bool = observed_seqs.insert(seq_val);
                assert!(inserted, "duplicate seq detected in concurrent journal: {seq_val}");
            }
            other => panic!("unexpected event variant: {other:?}"),
        }
    }
    assert_eq!(observed_seqs, expected_seqs);
}

/// [T-08] クラッシュで末尾切断された .open を再オープン時に無改変で .unclean へ隔離し、新 .open で継続できること（案 6-2）
#[test]
fn quarantines_unclean_open_segment_without_modifying_bytes_and_continues_on_next_segment() {
    let temp_dir: TempDir = TempDir::new().expect("temp dir");
    let journal_dir: PathBuf = temp_dir.path().join("quarantine_journal");

    let env1: EventEnvelope = sample_envelope(1);
    let env2: EventEnvelope = sample_envelope(2);
    let env3: EventEnvelope = sample_envelope(3);

    // 1. 2 件書き込んだあとクローズし、末尾にクラッシュ相当の途中切断断片を付与する。
    {
        let sink: FileJournalSink =
            FileJournalSink::open_default(&journal_dir).expect("open initial sink");
        sink.append_and_sync(&env1.to_json_bytes().unwrap())
            .unwrap();
        sink.append_and_sync(&env2.to_json_bytes().unwrap())
            .unwrap();
    }

    let open1_path: PathBuf = journal_dir.join("recovery-000001.open");
    {
        let mut f: fs::File = OpenOptions::new().append(true).open(&open1_path).unwrap();
        f.write_all(b"128 deadbeef {\"partial_crash\":true").unwrap();
        f.sync_all().unwrap();
    }
    let raw_before_reopen: Vec<u8> = fs::read(&open1_path).unwrap();

    // 2. 再オープンすると recovery-000001.open は一切改変されず recovery-000001.unclean へ隔離され、
    //    新しい recovery-000002.open が作られて正常に追記を継続できる。
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
    {
        let reopened: FileJournalSink =
            FileJournalSink::open_with_options(&journal_dir, 64 * 1024 * 1024, diag.clone())
                .expect("reopen must quarantine unclean segment and open next segment");
        assert_eq!(reopened.active_segment_name(), "recovery-000002.open");

        let receipt3: JournalWriteReceipt = reopened
            .append_and_sync(&env3.to_json_bytes().unwrap())
            .expect("append env3 to new segment");
        assert_eq!(receipt3.segment_name, "recovery-000002.open");
        assert_eq!(receipt3.byte_offset, 0);
    }

    // 隔離された .unclean のバイト列が元ファイルと 1 バイトも変わらないことを確認する。
    let unclean_path: PathBuf = journal_dir.join("recovery-000001.unclean");
    assert!(!open1_path.exists());
    assert!(unclean_path.exists());
    assert_eq!(fs::read(&unclean_path).unwrap(), raw_before_reopen);
    assert!(diag
        .snapshot()
        .iter()
        .any(|line: &String| line.contains("quarantined_unclean_open_segment")));

    // 3. JournalReader は .unclean の存在と破損位置を必ず報告し、read_all_strict() を失敗させる。
    let reader: JournalReader = JournalReader::new(&journal_dir);
    let report: JournalReadReport = reader.inspect_all().expect("inspect quarantined journal");
    assert!(!report.is_clean());
    assert_eq!(report.records.len(), 3);
    assert_eq!(report.records[0].envelope, env1);
    assert_eq!(report.records[1].envelope, env2);
    assert_eq!(report.records[2].envelope, env3);
    assert!(report
        .corruptions
        .iter()
        .any(|c| c.segment_name == "recovery-000001.unclean"
            && c.reason.contains("quarantined .unclean")));
    assert!(report
        .corruptions
        .iter()
        .any(|c| c.segment_name == "recovery-000001.unclean" && c.byte_offset.is_some()));

    let strict_err: JournalError = reader
        .read_all_strict()
        .expect_err("strict read must fail while .unclean exists");
    assert_eq!(strict_err.kind, JournalErrorKind::CorruptionDetected);
}

/// [T-08] 複数 .open 共存・古い番号の .open 残留を拒否し、.jsonl のみ存在時は次番号 .open で再開できること
#[test]
fn detects_multiple_or_stale_open_segments_and_resumes_after_finalized_only() {
    // 1. 複数 .open セグメントが存在するディレクトリは FileJournalSink・JournalReader 双方で異常検知する。
    let multi_dir: TempDir = TempDir::new().expect("temp dir");
    fs::write(multi_dir.path().join("recovery-000001.open"), b"").unwrap();
    fs::write(multi_dir.path().join("recovery-000002.open"), b"").unwrap();

    let multi_diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
    let multi_open_err: JournalError =
        match FileJournalSink::open_with_options(multi_dir.path(), 1024, multi_diag.clone()) {
            Ok(_) => panic!("multiple .open segments must be rejected"),
            Err(e) => e,
        };
    assert_eq!(multi_open_err.kind, JournalErrorKind::CorruptionDetected);
    assert!(!multi_diag.snapshot().is_empty());

    let multi_report: JournalReadReport = JournalReader::new(multi_dir.path())
        .inspect_all()
        .expect("inspect multi open");
    assert!(!multi_report.is_clean());
    assert!(multi_report
        .corruptions
        .iter()
        .any(|c| c.reason.contains("multiple active .open")));

    // 2. 確定済み .jsonl と同一番号の .open が共存する場合は異常として拒否される。
    let dup_dir: TempDir = TempDir::new().expect("temp dir");
    fs::write(dup_dir.path().join("recovery-000001.jsonl"), b"").unwrap();
    fs::write(dup_dir.path().join("recovery-000001.open"), b"").unwrap();

    let dup_err: JournalError = match FileJournalSink::open_default(dup_dir.path()) {
        Ok(_) => panic!("same seq .open and .jsonl must fail"),
        Err(e) => e,
    };
    assert_eq!(dup_err.kind, JournalErrorKind::CorruptionDetected);

    let dup_report: JournalReadReport = JournalReader::new(dup_dir.path())
        .inspect_all()
        .expect("inspect dup seq");
    assert!(!dup_report.is_clean());
    assert!(dup_report
        .corruptions
        .iter()
        .any(|c| c.reason.contains("both finalized .jsonl and active .open")));

    // 3. 確定済み .jsonl のみ存在する状態から開くと、次番号 recovery-000002.open を新規作成して追記できる。
    let finalized_only_dir: TempDir = TempDir::new().expect("temp dir");
    let frame1: Vec<u8> = v2_core::logging::journal::encode_frame(
        &sample_envelope(1).to_json_bytes().unwrap(),
    )
    .unwrap();
    fs::write(
        finalized_only_dir.path().join("recovery-000001.jsonl"),
        &frame1,
    )
    .unwrap();

    let sink: FileJournalSink =
        FileJournalSink::open_default(finalized_only_dir.path()).expect("open after finalized only");
    assert_eq!(sink.active_segment_name(), "recovery-000002.open");
    sink.append_and_sync(&sample_envelope(2).to_json_bytes().unwrap())
        .expect("append to recovery-000002.open");

    let all_records: Vec<JournalRecord> = JournalReader::new(finalized_only_dir.path())
        .read_all_strict()
        .expect("read finalized + new open");
    assert_eq!(all_records.len(), 2);
}

/// [T-08] 正常フレーム内の不正 EventEnvelope JSON および中間確定セグメント(.jsonl)の 1 バイト改ざんを位置付きで検出すること
#[test]
fn detects_invalid_event_envelope_in_valid_frame_and_middle_segment_tamper() {
    // 1. 長さ・SHA-256 は正当だが中身が EventEnvelope として不正（未知イベント）のフレームを検出する。
    let invalid_env_dir: TempDir = TempDir::new().expect("temp dir");
    let sink: FileJournalSink =
        FileJournalSink::open_default(invalid_env_dir.path()).expect("open journal");

    let valid1: EventEnvelope = sample_envelope(1);
    let valid2: EventEnvelope = sample_envelope(2);
    let r1: JournalWriteReceipt = sink
        .append_and_sync(&valid1.to_json_bytes().unwrap())
        .unwrap();
    let bad_receipt: JournalWriteReceipt = sink
        .append_and_sync(br#"{"event":"unknown.future_event","payload":{}}"#)
        .unwrap();
    let _r3: JournalWriteReceipt = sink
        .append_and_sync(&valid2.to_json_bytes().unwrap())
        .unwrap();
    assert_eq!(r1.byte_offset, 0);
    drop(sink);

    let report: JournalReadReport = JournalReader::new(invalid_env_dir.path())
        .inspect_all()
        .expect("inspect invalid envelope");
    // 1 件目と 3 件目の正常レコードは読み込まれ、2 件目が破損として正確なオフセット付きで報告される。
    assert_eq!(report.records.len(), 2);
    assert_eq!(report.records[0].envelope, valid1);
    assert_eq!(report.records[1].envelope, valid2);
    assert_eq!(report.corruptions.len(), 1);
    assert_eq!(report.corruptions[0].segment_name, "recovery-000001.open");
    assert_eq!(
        report.corruptions[0].byte_offset,
        Some(bad_receipt.byte_offset)
    );
    assert!(report.corruptions[0]
        .reason
        .contains("invalid EventEnvelope JSON"));

    // 2. 複数ローテーション済みの中間セグメント（recovery-000002.jsonl）を 1 バイト改ざんして検出する。
    let mid_dir: TempDir = TempDir::new().expect("temp dir");
    let diag: Arc<InMemoryDiagnosticSink> = Arc::new(InMemoryDiagnosticSink::new());
    let rot_sink: FileJournalSink =
        FileJournalSink::open_with_options(mid_dir.path(), 500, diag).expect("open rotating sink");

    for i in 1..=4 {
        rot_sink
            .append_and_sync(&sample_envelope(i).to_json_bytes().unwrap())
            .unwrap();
    }
    drop(rot_sink);

    let seg2_path: PathBuf = mid_dir.path().join("recovery-000002.jsonl");
    assert!(seg2_path.exists());
    let mut seg2_bytes: Vec<u8> = fs::read(&seg2_path).unwrap();
    let flip_idx: usize = seg2_bytes.len() - 4;
    seg2_bytes[flip_idx] = if seg2_bytes[flip_idx] == b'x' {
        b'y'
    } else {
        b'x'
    };
    fs::write(&seg2_path, &seg2_bytes).unwrap();

    let mid_report: JournalReadReport = JournalReader::new(mid_dir.path())
        .inspect_all()
        .expect("inspect middle segment tamper");
    assert!(!mid_report.is_clean());
    assert!(mid_report.corruptions.iter().any(|c| {
        c.segment_name == "recovery-000002.jsonl"
            && c.byte_offset == Some(0)
            && c.reason.contains("checksum mismatch")
    }));
}
