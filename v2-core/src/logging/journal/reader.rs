//! RecoveryJournal セグメント順次リーダおよび破損レポート（`JournalReader`）。
//!
//! 責務:
//! - ジャーナルディレクトリ内の全セグメント（`recovery-NNNNNN.jsonl`, `.unclean`, `.open`）を
//!   セグメント番号順に走査し、フレーム長・SHA-256・`EventEnvelope` JSON デシリアライズを完全検証する。
//! - 破損・途中切断・重複番号・未検証隔離済み `.unclean` セグメントを黙って読み飛ばさず、
//!   ファイル名・開始バイトオフセット・原因を構造化した `JournalCorruption` レポートとして収集・返却する。

use crate::error::{JournalError, JournalErrorKind};
use crate::logging::event::EventEnvelope;
use crate::logging::journal::file_sink::{parse_segment_filename, SegmentKind};
use crate::logging::journal::framing::{decode_next_frame, DecodedJournalFrame};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 検証済み 1 レコードとその物理位置情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRecord {
    /// 読み取ったセグメントファイル名（例: `recovery-000001.jsonl`）。
    pub segment_name: String,
    /// セグメント内の開始バイトオフセット。
    pub byte_offset: u64,
    /// 検証済み SHA-256 小文字 hex ダイジェスト。
    pub sha256_hex: String,
    /// 復元された `EventEnvelope`。
    pub envelope: EventEnvelope,
}

/// 検出されたセグメント破損・不整合の詳細レポート。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalCorruption {
    /// 破損を検出したセグメントファイル名またはディレクトリ名。
    pub segment_name: String,
    /// 破損開始バイトオフセット（ファイル全体構造異常時は `None`）。
    pub byte_offset: Option<u64>,
    /// 具体的な破損原因。
    pub reason: String,
}

/// ジャーナル全体の読み込み結果（正常レコード一覧と破損レポート一覧）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalReadReport {
    /// 検証を通過した全レコード（セグメント順・オフセット順）。
    pub records: Vec<JournalRecord>,
    /// 検出された全破損箇所（空であれば完全に健全）。
    pub corruptions: Vec<JournalCorruption>,
}

impl JournalReadReport {
    /// 破損および未解決の `.unclean` 隔離セグメントが 1 件もなければ `true` を返す。
    pub fn is_clean(&self) -> bool {
        self.corruptions.is_empty()
    }
}

/// 追記専用 RecoveryJournal ディレクトリを読み取り・検証するリーダ。
pub struct JournalReader {
    journal_dir: PathBuf,
}

impl JournalReader {
    /// 指定ディレクトリを対象とする `JournalReader` を生成する。
    pub fn new(journal_dir: impl AsRef<Path>) -> Self {
        Self {
            journal_dir: journal_dir.as_ref().to_path_buf(),
        }
    }

    /// ディレクトリ内の全セグメントを検証し、正常レコードと破損レポートを両方返す。
    pub fn inspect_all(&self) -> Result<JournalReadReport, JournalError> {
        let mut finalized: BTreeMap<u64, (String, PathBuf)> = BTreeMap::new();
        let mut uncleans: BTreeMap<u64, (String, PathBuf)> = BTreeMap::new();
        let mut opens: BTreeMap<u64, (String, PathBuf)> = BTreeMap::new();
        let mut corruptions: Vec<JournalCorruption> = Vec::new();

        let entries: fs::ReadDir = fs::read_dir(&self.journal_dir).map_err(|err| {
            JournalError::new(
                JournalErrorKind::Io,
                Some(self.journal_dir.display().to_string()),
                None,
                format!("failed to read journal directory: {err}"),
            )
        })?;

        for entry_res in entries {
            let entry: fs::DirEntry = entry_res.map_err(|err| {
                JournalError::new(
                    JournalErrorKind::Io,
                    Some(self.journal_dir.display().to_string()),
                    None,
                    format!("failed to iterate journal directory: {err}"),
                )
            })?;
            let name_os: std::ffi::OsString = entry.file_name();
            let Some(name) = name_os.to_str() else {
                continue;
            };
            if let Some((seq, kind)) = parse_segment_filename(name) {
                match kind {
                    SegmentKind::Open => {
                        opens.insert(seq, (name.to_string(), entry.path()));
                    }
                    SegmentKind::Finalized => {
                        finalized.insert(seq, (name.to_string(), entry.path()));
                    }
                    SegmentKind::Unclean => {
                        uncleans.insert(seq, (name.to_string(), entry.path()));
                    }
                }
            }
        }

        if opens.len() > 1 {
            corruptions.push(JournalCorruption {
                segment_name: self.journal_dir.display().to_string(),
                byte_offset: None,
                reason: format!("multiple active .open segments exist ({})", opens.len()),
            });
        }

        // 確定済み .jsonl や隔離済み .unclean と番号衝突／逆転している .open を検知する。
        let max_closed_seq: u64 = finalized
            .keys()
            .chain(uncleans.keys())
            .copied()
            .max()
            .unwrap_or(0);
        for (seq, (open_name, _)) in &opens {
            if finalized.contains_key(seq) {
                corruptions.push(JournalCorruption {
                    segment_name: open_name.clone(),
                    byte_offset: None,
                    reason: format!(
                        "segment seq={seq} exists as both finalized .jsonl and active .open"
                    ),
                });
            } else if uncleans.contains_key(seq) {
                corruptions.push(JournalCorruption {
                    segment_name: open_name.clone(),
                    byte_offset: None,
                    reason: format!(
                        "segment seq={seq} exists as both quarantined .unclean and active .open"
                    ),
                });
            } else if *seq < max_closed_seq {
                corruptions.push(JournalCorruption {
                    segment_name: open_name.clone(),
                    byte_offset: None,
                    reason: format!(
                        "active .open segment seq={seq} precedes closed segment seq={max_closed_seq}"
                    ),
                });
            }
        }

        // 隔離済み .unclean セグメントは未解決の破損証拠として必ずレポートに含める（案 6-2）。
        for (unclean_name, _) in uncleans.values() {
            corruptions.push(JournalCorruption {
                segment_name: unclean_name.clone(),
                byte_offset: None,
                reason: "quarantined .unclean segment requires operator/recovery-batch inspection"
                    .to_string(),
            });
        }

        // 全セグメント（.jsonl / .unclean / .open）を番号昇順に並べる。
        let mut ordered_segments: Vec<(u64, String, PathBuf)> = Vec::new();
        for (seq, (name, path)) in finalized {
            ordered_segments.push((seq, name, path));
        }
        for (seq, (name, path)) in uncleans {
            ordered_segments.push((seq, name, path));
        }
        for (seq, (name, path)) in opens {
            ordered_segments.push((seq, name, path));
        }
        ordered_segments.sort_by_key(|(seq, name, _)| (*seq, name.clone()));

        let mut records: Vec<JournalRecord> = Vec::new();
        for (_seq, segment_name, path) in ordered_segments {
            let bytes: Vec<u8> = fs::read(&path).map_err(|err| {
                JournalError::new(
                    JournalErrorKind::Io,
                    Some(segment_name.clone()),
                    None,
                    format!("failed to read journal segment: {err}"),
                )
            })?;

            let mut offset: usize = 0;
            while offset < bytes.len() {
                match decode_next_frame(&segment_name, &bytes, offset) {
                    Ok(Some(frame)) => {
                        let DecodedJournalFrame {
                            byte_offset,
                            next_offset,
                            sha256_hex,
                            payload_utf8_json,
                            ..
                        } = frame;
                        match EventEnvelope::from_json_bytes(&payload_utf8_json) {
                            Ok(envelope) => {
                                records.push(JournalRecord {
                                    segment_name: segment_name.clone(),
                                    byte_offset,
                                    sha256_hex,
                                    envelope,
                                });
                            }
                            Err(err) => {
                                corruptions.push(JournalCorruption {
                                    segment_name: segment_name.clone(),
                                    byte_offset: Some(byte_offset),
                                    reason: format!("invalid EventEnvelope JSON: {err}"),
                                });
                            }
                        }
                        offset = next_offset;
                    }
                    Ok(None) => break,
                    Err(err) => {
                        corruptions.push(JournalCorruption {
                            segment_name: segment_name.clone(),
                            byte_offset: err.byte_offset,
                            reason: err.message,
                        });
                        // このフレーム境界が壊れているため、当該セグメントのこれ以降の読取を安全に打ち切る。
                        break;
                    }
                }
            }
        }

        Ok(JournalReadReport {
            records,
            corruptions,
        })
    }

    /// 1 件でも破損または未解決の `.unclean` 隔離セグメントがあれば `CorruptionDetected` を返す厳格読込。
    pub fn read_all_strict(&self) -> Result<Vec<JournalRecord>, JournalError> {
        let report: JournalReadReport = self.inspect_all()?;
        if let Some(first) = report.corruptions.first() {
            return Err(JournalError::new(
                JournalErrorKind::CorruptionDetected,
                Some(first.segment_name.clone()),
                first.byte_offset,
                first.reason.clone(),
            ));
        }
        Ok(report.records)
    }
}
