//! 障害注入用 `JournalSink` テストダブル（`FaultJournalSink`）。
//!
//! 責務:
//! - SQLite や Repository をモックせず、Journal 境界のみ差し替えて
//!   書込失敗・`sync_all` 失敗・途中切断（partial write）・64 MiB ローテーション境界を
//!   決定的にシミュレートする。
//! - 完全なレコード（`records`）と部分書込の断片（`partial_fragments`）を分離し、
//!   耐久確定レコード件数（`synced_record_count`）には完全なレコードのみ計上する。

#![allow(dead_code)]

use std::sync::{Mutex, MutexGuard};
use v2_core::error::{JournalError, JournalErrorKind};
use v2_core::logging::journal::{
    JournalSink, JournalWriteReceipt, DEFAULT_ROTATION_THRESHOLD_BYTES,
};

/// `FaultJournalSink` に注入できる障害モード。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalFault {
    /// 障害注入なし（正常動作）。
    None,
    /// N 回目（1 始まり）の `append_record` を保存せずに `WriteFailed` で失敗させる。
    FailWriteOnCall(usize),
    /// N 回目（1 始まり）の `sync` を `SyncFailed` で失敗させる。
    FailSyncOnCall(usize),
    /// N 回目（1 始まり）の `append_record` で先頭 `keep_bytes` バイトのみ断片として記録した上で
    /// `WriteFailed` を返し、書込途中のクラッシュ／末尾破損を再現する。
    PartialWriteOnCall { call: usize, keep_bytes: usize },
}

/// シミュレートされた確定済み（`.jsonl`）または追記中（`.open`）セグメントの状態スナップショット。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedSegment {
    pub name: String,
    /// 完全に書き込まれたレコード一覧。
    pub records: Vec<Vec<u8>>,
    /// 部分書込（障害再現用）で生じた不完全なバイト断片一覧（`synced_record_count` には含めない）。
    pub partial_fragments: Vec<Vec<u8>>,
    pub total_bytes: u64,
}

#[derive(Debug)]
struct InnerState {
    fault: JournalFault,
    rotation_threshold_bytes: u64,
    write_calls: usize,
    sync_calls: usize,
    segment_index: u64,
    active: SimulatedSegment,
    finalized: Vec<SimulatedSegment>,
    synced_record_count: usize,
}

/// 障害注入とセグメントローテーション検証に対応したインメモリ `JournalSink` テストダブル。
#[derive(Debug)]
pub struct FaultJournalSink {
    inner: Mutex<InnerState>,
}

impl FaultJournalSink {
    /// 障害なし・既定 64 MiB ローテーション閾値で `FaultJournalSink` を生成する。
    pub fn new() -> Self {
        Self::with_threshold(DEFAULT_ROTATION_THRESHOLD_BYTES)
    }

    /// 任意のローテーション閾値（バイト単位）を指定して `FaultJournalSink` を生成する。
    pub fn with_threshold(rotation_threshold_bytes: u64) -> Self {
        Self {
            inner: Mutex::new(InnerState {
                fault: JournalFault::None,
                rotation_threshold_bytes,
                write_calls: 0,
                sync_calls: 0,
                segment_index: 1,
                active: SimulatedSegment {
                    name: format_open_segment(1),
                    records: Vec::new(),
                    partial_fragments: Vec::new(),
                    total_bytes: 0,
                },
                finalized: Vec::new(),
                synced_record_count: 0,
            }),
        }
    }

    /// 有効にする障害注入モードを設定する。
    pub fn set_fault(&self, fault: JournalFault) {
        let mut guard: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        guard.fault = fault;
    }

    /// これまでに呼ばれた `append_record` の累計回数を返す。
    pub fn write_calls(&self) -> usize {
        let guard: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        guard.write_calls
    }

    /// これまでに呼ばれた `sync` の累計回数を返す。
    pub fn sync_calls(&self) -> usize {
        let guard: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        guard.sync_calls
    }

    /// `sync()` により耐久確定済みとなった完全レコード件数を返す（部分書込断片は含まない）。
    pub fn synced_record_count(&self) -> usize {
        let guard: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        guard.synced_record_count
    }

    /// ローテーション確定済み（`.jsonl`）の全セグメントのスナップショットを返す。
    pub fn finalized_segments(&self) -> Vec<SimulatedSegment> {
        let guard: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        guard.finalized.clone()
    }

    /// 現在追記中（`.open`）セグメントのスナップショットを返す。
    pub fn active_segment(&self) -> SimulatedSegment {
        let guard: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        guard.active.clone()
    }
}

impl Default for FaultJournalSink {
    fn default() -> Self {
        Self::new()
    }
}

impl JournalSink for FaultJournalSink {
    fn append_record(&self, payload_utf8_json: &[u8]) -> Result<JournalWriteReceipt, JournalError> {
        let mut state: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        state.write_calls += 1;
        let current_call: usize = state.write_calls;

        match state.fault {
            JournalFault::FailWriteOnCall(target) if target == current_call => {
                return Err(JournalError::new(
                    JournalErrorKind::WriteFailed,
                    Some(state.active.name.clone()),
                    Some(state.active.total_bytes),
                    format!("injected write failure on call {current_call}"),
                ));
            }
            JournalFault::PartialWriteOnCall { call, keep_bytes } if call == current_call => {
                let offset: u64 = state.active.total_bytes;
                let kept: usize = keep_bytes.min(payload_utf8_json.len());
                state
                    .active
                    .partial_fragments
                    .push(payload_utf8_json[..kept].to_vec());
                state.active.total_bytes += kept as u64;
                return Err(JournalError::new(
                    JournalErrorKind::WriteFailed,
                    Some(state.active.name.clone()),
                    Some(offset),
                    format!(
                        "injected partial write on call {current_call} ({kept}/{} bytes)",
                        payload_utf8_json.len()
                    ),
                ));
            }
            _ => {}
        }

        let record_len: u64 = payload_utf8_json.len() as u64;
        let mut rotated: bool = false;

        // 追記で閾値を超える場合は、レコードを途中分割せず事前にローテーションする。
        if state.active.total_bytes > 0
            && state.active.total_bytes.saturating_add(record_len) > state.rotation_threshold_bytes
        {
            let finished: SimulatedSegment = SimulatedSegment {
                name: format_finalized_segment(state.segment_index),
                records: std::mem::take(&mut state.active.records),
                partial_fragments: std::mem::take(&mut state.active.partial_fragments),
                total_bytes: state.active.total_bytes,
            };
            state.finalized.push(finished);

            state.segment_index += 1;
            state.active = SimulatedSegment {
                name: format_open_segment(state.segment_index),
                records: Vec::new(),
                partial_fragments: Vec::new(),
                total_bytes: 0,
            };
            rotated = true;
        }

        let byte_offset: u64 = state.active.total_bytes;
        state.active.records.push(payload_utf8_json.to_vec());
        state.active.total_bytes += record_len;

        Ok(JournalWriteReceipt {
            segment_name: state.active.name.clone(),
            byte_offset,
            bytes_written: record_len,
            rotated,
        })
    }

    fn sync(&self) -> Result<(), JournalError> {
        let mut state: MutexGuard<'_, InnerState> =
            self.inner.lock().expect("FaultJournalSink mutex poisoned");
        state.sync_calls += 1;
        let current_call: usize = state.sync_calls;

        if matches!(state.fault, JournalFault::FailSyncOnCall(target) if target == current_call) {
            return Err(JournalError::new(
                JournalErrorKind::SyncFailed,
                Some(state.active.name.clone()),
                Some(state.active.total_bytes),
                format!("injected sync_all failure on call {current_call}"),
            ));
        }

        let finalized_count: usize = state
            .finalized
            .iter()
            .map(|seg: &SimulatedSegment| seg.records.len())
            .sum();
        let total_records: usize = finalized_count + state.active.records.len();
        state.synced_record_count = total_records;
        Ok(())
    }
}

fn format_open_segment(index: u64) -> String {
    format!("recovery-{index:06}.open")
}

fn format_finalized_segment(index: u64) -> String {
    format!("recovery-{index:06}.jsonl")
}
