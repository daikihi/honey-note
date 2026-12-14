//! RecoveryJournal レコードのフレーミング・SHA-256 検証・破損位置検出（`framing`）。
//!
//! フォーマット（設計仕様 §8 / 03_phase0 §2.2）:
//! ```text
//! <byte_len_dec> <sha256_hex> <utf8_json>\n
//! ```
//!
//! 不変条件（Invariants）:
//! - `<byte_len_dec>` は `<utf8_json>` の厳密な UTF-8 バイト長（1 以上の 10 進整数、先頭ゼロなし）。
//! - `<sha256_hex>` は `<utf8_json>` の小文字 64 桁 hex SHA-256 ダイジェスト。
//! - `<utf8_json>` は改行文字（`\n` / `\r`）を含まない 1 行の有効な UTF-8 バイト列。
//! - 1 バイト改ざん・長さ不一致・末尾途中切断（`\n` 欠落）を検出した際は、
//!   対象セグメント名・開始バイトオフセット・原因を保持した `JournalError` を返す。

use crate::error::{JournalError, JournalErrorKind};
use sha2::{Digest, Sha256};

/// 1 フレームの検証済みデコード結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedJournalFrame {
    /// セグメント内におけるこのフレームの開始バイトオフセット。
    pub byte_offset: u64,
    /// 次フレーム開始位置（終端 `\n` の直後）。
    pub next_offset: usize,
    /// 検証済みペイロードバイト長。
    pub payload_len: usize,
    /// 検証済み SHA-256 小文字 64 桁 hex ダイジェスト。
    pub sha256_hex: String,
    /// 検証済み UTF-8 JSON ペイロード本体。
    pub payload_utf8_json: Vec<u8>,
}

/// UTF-8 JSON バイト列から `<byte_len_dec> <sha256_hex> <utf8_json>\n` フレームを生成する。
pub fn encode_frame(payload_utf8_json: &[u8]) -> Result<Vec<u8>, JournalError> {
    if payload_utf8_json.is_empty() {
        return Err(JournalError::new(
            JournalErrorKind::WriteFailed,
            None,
            None,
            "journal payload must not be empty",
        ));
    }
    if std::str::from_utf8(payload_utf8_json).is_err() {
        return Err(JournalError::new(
            JournalErrorKind::WriteFailed,
            None,
            None,
            "journal payload must be valid UTF-8 JSON",
        ));
    }
    if payload_utf8_json.contains(&b'\n') || payload_utf8_json.contains(&b'\r') {
        return Err(JournalError::new(
            JournalErrorKind::WriteFailed,
            None,
            None,
            "journal payload must be single-line JSON without raw CR/LF bytes",
        ));
    }

    let digest: [u8; 32] = Sha256::digest(payload_utf8_json).into();
    let sha256_hex: String = hex::encode(digest);
    let header: String = format!("{} {} ", payload_utf8_json.len(), sha256_hex);

    let mut frame: Vec<u8> = Vec::with_capacity(header.len() + payload_utf8_json.len() + 1);
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(payload_utf8_json);
    frame.push(b'\n');
    Ok(frame)
}

/// セグメントバイト列の `offset` から次フレームを 1 件デコード・完全検証する。
///
/// - `offset == bytes.len()` の場合はクリーンな EOF として `Ok(None)` を返す。
/// - ヘッダ不正・長さ不一致・改ざん・末尾途中切断は `JournalError(CorruptionDetected)` を返す。
pub fn decode_next_frame(
    segment_name: &str,
    bytes: &[u8],
    offset: usize,
) -> Result<Option<DecodedJournalFrame>, JournalError> {
    if offset == bytes.len() {
        return Ok(None);
    }
    if offset > bytes.len() {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(offset as u64),
            "read offset exceeds segment length",
        ));
    }

    let frame_offset_u64: u64 = offset as u64;
    let remaining: &[u8] = &bytes[offset..];

    let Some(rel_newline) = remaining.iter().position(|b: &u8| *b == b'\n') else {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "truncated journal frame: missing trailing newline",
        ));
    };

    let line: &[u8] = &remaining[..rel_newline];
    let Some(first_space) = line.iter().position(|b: &u8| *b == b' ') else {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "malformed frame header: missing byte_len separator",
        ));
    };

    let len_bytes: &[u8] = &line[..first_space];
    let len_str: &str = std::str::from_utf8(len_bytes).map_err(|_| {
        JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "malformed frame header: byte_len is not valid UTF-8",
        )
    })?;
    if len_str.is_empty()
        || len_str.starts_with('0')
        || !len_str.bytes().all(|b: u8| b.is_ascii_digit())
    {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            format!("malformed frame header: invalid byte_len '{len_str}'"),
        ));
    }
    let declared_len: usize = len_str.parse::<usize>().map_err(|_| {
        JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            format!("malformed frame header: byte_len overflow '{len_str}'"),
        )
    })?;

    let after_len: &[u8] = &line[first_space + 1..];
    let Some(second_space) = after_len.iter().position(|b: &u8| *b == b' ') else {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "malformed frame header: missing sha256 separator",
        ));
    };

    let sha_bytes: &[u8] = &after_len[..second_space];
    let sha_str: &str = std::str::from_utf8(sha_bytes).map_err(|_| {
        JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "malformed frame header: sha256 is not valid UTF-8",
        )
    })?;
    let valid_lower_hex: bool = sha_str.len() == 64
        && sha_str
            .bytes()
            .all(|b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !valid_lower_hex {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            format!("malformed frame header: invalid sha256 digest '{sha_str}'"),
        ));
    }

    let payload_bytes: &[u8] = &after_len[second_space + 1..];
    if payload_bytes.len() != declared_len {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            format!(
                "frame byte length mismatch: declared={}, actual={}",
                declared_len,
                payload_bytes.len()
            ),
        ));
    }

    if std::str::from_utf8(payload_bytes).is_err() {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "frame payload is not valid UTF-8",
        ));
    }

    if payload_bytes.contains(&b'\r') {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            "frame payload contains raw CR byte",
        ));
    }

    let actual_digest: [u8; 32] = Sha256::digest(payload_bytes).into();
    let actual_hex: String = hex::encode(actual_digest);
    if actual_hex != sha_str {
        return Err(JournalError::new(
            JournalErrorKind::CorruptionDetected,
            Some(segment_name.to_string()),
            Some(frame_offset_u64),
            format!("frame sha256 checksum mismatch: declared={sha_str}, actual={actual_hex}"),
        ));
    }

    Ok(Some(DecodedJournalFrame {
        byte_offset: frame_offset_u64,
        next_offset: offset + rel_newline + 1,
        payload_len: declared_len,
        sha256_hex: sha_str.to_string(),
        payload_utf8_json: payload_bytes.to_vec(),
    }))
}

#[cfg(test)]
mod tests {
    use super::{decode_next_frame, encode_frame, DecodedJournalFrame};
    use crate::error::{JournalError, JournalErrorKind};

    /// 正常な UTF-8 JSON ペイロードのフレーミングとデコードが完全一致すること
    #[test]
    fn encodes_and_decodes_valid_frame_round_trip() {
        let payload: &[u8] = br#"{"event":"operation.started","payload":{"operation_name":"Test"}}"#;
        let frame: Vec<u8> = encode_frame(payload).expect("encode valid frame");

        let decoded: DecodedJournalFrame = decode_next_frame("recovery-000001.jsonl", &frame, 0)
            .expect("decode ok")
            .expect("some frame");
        assert_eq!(decoded.byte_offset, 0);
        assert_eq!(decoded.next_offset, frame.len());
        assert_eq!(decoded.payload_len, payload.len());
        assert_eq!(decoded.payload_utf8_json, payload);

        let eof: Option<DecodedJournalFrame> =
            decode_next_frame("recovery-000001.jsonl", &frame, decoded.next_offset)
                .expect("clean eof");
        assert!(eof.is_none());
    }

    /// 1 バイト改ざん・長さ不一致・末尾途中切断がオフセット付き CorruptionDetected で検出されること
    #[test]
    fn detects_single_byte_tampering_length_mismatch_and_truncation() {
        let payload: &[u8] = br#"{"event":"test","payload":{"v":1}}"#;
        let frame: Vec<u8> = encode_frame(payload).expect("encode");

        // 1. ペイロード 1 バイト改ざん（長さは同じだが SHA-256 不一致）
        let mut tampered: Vec<u8> = frame.clone();
        let last_payload_idx: usize = tampered.len() - 3;
        tampered[last_payload_idx] = b'2';
        let tamper_err: JournalError =
            decode_next_frame("recovery-000001.jsonl", &tampered, 0).expect_err("must fail sha256");
        assert_eq!(tamper_err.kind, JournalErrorKind::CorruptionDetected);
        assert_eq!(tamper_err.byte_offset, Some(0));
        assert!(tamper_err.message.contains("checksum mismatch"));

        // 2. 末尾途中切断（\n 欠落）
        let truncated: &[u8] = &frame[..frame.len() - 5];
        let trunc_err: JournalError =
            decode_next_frame("recovery-000001.open", truncated, 0).expect_err("must fail trunc");
        assert_eq!(trunc_err.kind, JournalErrorKind::CorruptionDetected);
        assert_eq!(
            trunc_err.segment_name.as_deref(),
            Some("recovery-000001.open")
        );
        assert_eq!(trunc_err.byte_offset, Some(0));

        // 3. 宣言バイト長と実長が不一致
        let mut extra_byte: Vec<u8> = frame[..frame.len() - 1].to_vec();
        extra_byte.push(b' ');
        extra_byte.push(b'\n');
        let len_err: JournalError =
            decode_next_frame("recovery-000001.jsonl", &extra_byte, 0).expect_err("must fail len");
        assert_eq!(len_err.kind, JournalErrorKind::CorruptionDetected);
        assert!(len_err.message.contains("byte length mismatch"));
    }

    /// 空ペイロードや生改行を含むペイロードのフレーミングが拒否されること
    #[test]
    fn rejects_empty_or_multiline_payload_on_encode() {
        assert!(encode_frame(b"").is_err());
        assert!(encode_frame(b"{\"a\":1}\n").is_err());
        assert!(encode_frame(b"{\"a\":1}\r").is_err());
    }

    /// 先頭ゼロ長・長さ 0・大文字 SHA-256・桁数不足・非 UTF-8 ペイロードを CorruptionDetected で拒否すること
    #[test]
    fn rejects_malformed_frame_headers_and_non_utf8_payload() {
        let valid_sha: String = "a".repeat(64);
        let upper_sha: String = "A".repeat(64);
        let short_sha: String = "a".repeat(63);

        // 1. byte_len が 0 または先頭ゼロ
        let zero_len: String = format!("0 {valid_sha} \n");
        let zero_err: JournalError =
            decode_next_frame("seg.jsonl", zero_len.as_bytes(), 0).expect_err("len=0 must fail");
        assert_eq!(zero_err.kind, JournalErrorKind::CorruptionDetected);

        let leading_zero: String = format!("02 {valid_sha} {{}}\n");
        let lz_err: JournalError = decode_next_frame("seg.jsonl", leading_zero.as_bytes(), 0)
            .expect_err("leading zero must fail");
        assert_eq!(lz_err.kind, JournalErrorKind::CorruptionDetected);

        // 2. 大文字 hex や 63 桁 SHA-256
        let upper_frame: String = format!("2 {upper_sha} {{}}\n");
        let upper_err: JournalError = decode_next_frame("seg.jsonl", upper_frame.as_bytes(), 0)
            .expect_err("uppercase sha256 must fail");
        assert_eq!(upper_err.kind, JournalErrorKind::CorruptionDetected);

        let short_frame: String = format!("2 {short_sha} {{}}\n");
        let short_err: JournalError = decode_next_frame("seg.jsonl", short_frame.as_bytes(), 0)
            .expect_err("63-char sha256 must fail");
        assert_eq!(short_err.kind, JournalErrorKind::CorruptionDetected);

        // 3. ペイロードが不正な UTF-8 バイト列
        let mut non_utf8: Vec<u8> = format!("2 {valid_sha} ").into_bytes();
        non_utf8.extend_from_slice(&[0xFF, 0xFE, b'\n']);
        let utf8_err: JournalError =
            decode_next_frame("seg.jsonl", &non_utf8, 0).expect_err("non-utf8 payload must fail");
        assert_eq!(utf8_err.kind, JournalErrorKind::CorruptionDetected);
        assert!(utf8_err.message.contains("UTF-8"));

        // 4. 宣言長・SHA-256 が一致していてもペイロード内に生 CR (\r) が含まれていれば拒否
        use sha2::Digest;
        let raw_cr_payload: &[u8] = b"{}\r";
        let raw_cr_digest: [u8; 32] = sha2::Sha256::digest(raw_cr_payload).into();
        let raw_cr_sha: String = hex::encode(raw_cr_digest);
        let mut raw_cr_frame: Vec<u8> = format!("{} {} ", raw_cr_payload.len(), raw_cr_sha).into_bytes();
        raw_cr_frame.extend_from_slice(raw_cr_payload);
        raw_cr_frame.push(b'\n');
        let cr_err: JournalError =
            decode_next_frame("seg.jsonl", &raw_cr_frame, 0).expect_err("raw CR must fail");
        assert_eq!(cr_err.kind, JournalErrorKind::CorruptionDetected);
        assert_eq!(cr_err.byte_offset, Some(0));
        assert!(cr_err.message.contains("CR"));

        // 5. JSON 文字列内でエスケープされた \\r は引き続き受理する
        let escaped_cr_payload: &[u8] = br#"{"note":"a\rb"}"#;
        let escaped_frame: Vec<u8> = encode_frame(escaped_cr_payload).expect("escaped \\r ok");
        let decoded_escaped: DecodedJournalFrame =
            decode_next_frame("seg.jsonl", &escaped_frame, 0)
                .expect("decode ok")
                .expect("some frame");
        assert_eq!(decoded_escaped.payload_utf8_json, escaped_cr_payload);
    }
}
