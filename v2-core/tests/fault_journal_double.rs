//! Phase 1 テストダブル（`FaultJournalSink` および `FixedJstClock`）の自己検証テスト。

mod common;

use common::fake_clock::default_test_clock;
use common::fault_journal::{FaultJournalSink, JournalFault, SimulatedSegment};
use std::sync::Arc;
use v2_core::clock::{Clock, FixedJstClock};
use v2_core::error::{JournalError, JournalErrorKind};
use v2_core::logging::journal::{JournalSink, JournalWriteReceipt};

/// 固定 JST クロックヘルパーが既知の初期時刻を返し、決定的に時刻を進められること
#[test]
fn fake_clock_helper_starts_at_known_jst_timestamp_and_steps() {
    let clock: Arc<FixedJstClock> = default_test_clock();
    assert_eq!(
        clock.now().to_rfc3339_millis(),
        "2026-12-11T12:00:00.000+09:00"
    );
    clock.advance_seconds(10);
    assert_eq!(
        clock.now().to_rfc3339_millis(),
        "2026-12-11T12:00:10.000+09:00"
    );
}

/// FaultJournalSink が書き込み失敗を注入した際、ペイロードを記録せず WriteFailed を返すこと
#[test]
fn fault_journal_injects_write_failure_without_recording_payload() {
    let sink: FaultJournalSink = FaultJournalSink::new();
    sink.set_fault(JournalFault::FailWriteOnCall(1));

    let err: JournalError = sink
        .append_and_sync(br#"{"event":"transaction.prepared"}"#)
        .expect_err("expected injected write failure");
    assert_eq!(err.kind, JournalErrorKind::WriteFailed);
    assert_eq!(sink.write_calls(), 1);
    assert_eq!(sink.sync_calls(), 0);
    assert!(sink.active_segment().records.is_empty());
}

/// FaultJournalSink が追記後の sync_all 失敗を注入し、未同期状態として SyncFailed を返すこと
#[test]
fn fault_journal_injects_sync_failure_after_append() {
    let sink: FaultJournalSink = FaultJournalSink::new();
    sink.set_fault(JournalFault::FailSyncOnCall(1));

    let err: JournalError = sink
        .append_and_sync(br#"{"event":"transaction.prepared"}"#)
        .expect_err("expected injected sync failure");
    assert_eq!(err.kind, JournalErrorKind::SyncFailed);
    assert_eq!(sink.write_calls(), 1);
    assert_eq!(sink.sync_calls(), 1);
    assert_eq!(sink.active_segment().records.len(), 1);
    assert_eq!(sink.synced_record_count(), 0);
}

/// FaultJournalSink が書き込み途中の部分書き込み（末尾破損）を断片として保持し、耐久件数に含めないこと
#[test]
fn fault_journal_simulates_partial_write_truncated_tail() {
    let sink: FaultJournalSink = FaultJournalSink::new();
    sink.set_fault(JournalFault::PartialWriteOnCall {
        call: 1,
        keep_bytes: 7,
    });

    let err: JournalError = sink
        .append_record(br#"{"event":"transaction.prepared"}"#)
        .expect_err("expected partial write failure");
    assert_eq!(err.kind, JournalErrorKind::WriteFailed);
    assert_eq!(err.byte_offset, Some(0));
    let active: SimulatedSegment = sink.active_segment();
    assert!(active.records.is_empty());
    assert_eq!(active.partial_fragments.len(), 1);
    assert_eq!(active.partial_fragments[0], br#"{"event"#);
    assert_eq!(active.total_bytes, 7);

    // 部分書込後に sync しても耐久レコード件数は 0 のままであり、次の正常追記・同期で 1 になる。
    sink.sync().expect("sync after partial write");
    assert_eq!(sink.synced_record_count(), 0);

    sink.append_and_sync(br#"{"event":"operation.completed"}"#)
        .expect("subsequent valid write");
    assert_eq!(sink.synced_record_count(), 1);
}

/// keep_bytes = 0 の部分書込後に sync しても耐久件数が 0 のまま過大計上されないこと
#[test]
fn fault_journal_zero_byte_partial_write_is_excluded_from_synced_count() {
    let sink: FaultJournalSink = FaultJournalSink::new();
    sink.set_fault(JournalFault::PartialWriteOnCall {
        call: 1,
        keep_bytes: 0,
    });

    assert!(sink.append_record(br#"{"event":"x"}"#).is_err());
    sink.sync().expect("sync");
    assert_eq!(sink.synced_record_count(), 0);

    sink.append_and_sync(br#"{"event":"y"}"#)
        .expect("valid write after zero-byte partial");
    assert_eq!(sink.synced_record_count(), 1);
}

/// FaultJournalSink が閾値超過時にレコードを分割せず .open -> .jsonl へローテーションすること
#[test]
fn fault_journal_rotates_segment_without_splitting_records() {
    // 64 MiB ローテーション境界の判定ロジックを小さい閾値で決定的に検証する。
    let sink: FaultJournalSink = FaultJournalSink::with_threshold(20);

    let r1: JournalWriteReceipt = sink
        .append_and_sync(b"123456789012345") // 15 バイト -> セグメント 1 に収まる
        .expect("first write");
    assert_eq!(r1.segment_name, "recovery-000001.open");
    assert_eq!(r1.byte_offset, 0);
    assert!(!r1.rotated);

    let r2: JournalWriteReceipt = sink
        .append_and_sync(b"abcdefghij") // 10 バイト -> 15 + 10 = 25 > 20 -> 先にローテーション
        .expect("second write triggers rotation");
    assert_eq!(r2.segment_name, "recovery-000002.open");
    assert_eq!(r2.byte_offset, 0);
    assert!(r2.rotated);

    let finalized: Vec<SimulatedSegment> = sink.finalized_segments();
    assert_eq!(finalized.len(), 1);
    assert_eq!(finalized[0].name, "recovery-000001.jsonl");
    assert_eq!(finalized[0].records, vec![b"123456789012345".to_vec()]);

    let active: SimulatedSegment = sink.active_segment();
    assert_eq!(active.name, "recovery-000002.open");
    assert_eq!(active.records, vec![b"abcdefghij".to_vec()]);
    assert_eq!(sink.synced_record_count(), 2);
}
