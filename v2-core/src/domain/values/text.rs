//! 文字列値オブジェクト向けの正規化（入力用）および無修復厳格検証（DB 読込用）プリミティブ。
//!
//! 責務・不変条件（Invariants）:
//! - 単一行テキスト（入力時）:
//!   1. NUL（`\0`）・改行（`\r`, `\n`）・その他制御文字（`char::is_control()`）を Trim より前に拒否する。
//!   2. 前後の空白を Trim し、Unicode NFC 正規化を適用する（大文字/小文字・全角/半角は区別を維持）。
//!   3. Unicode スカラー値数（`chars().count()`）が `1..=max_scalars` であることを保証する。
//! - 複数行テキスト（入力時）:
//!   1. `\r\n` を `\n` に正規化し、`\n`・`\t` 以外の制御文字（NUL・単独 `\r` 等）を拒否する。
//!   2. 前後の空白を Trim し、Unicode NFC 正規化・`1..=max_scalars` を保証する。
//! - DB 読込時（`validate_persisted_*`）:
//!   - **自動 Trim・自動 NFC・自動改行変換を一切行わず**、すでに正規化済みかつ制約内であることを検証し、
//!     違反はすべて `DataIntegrityError` として検出する（設計仕様 §3.1）。

use crate::error::{DataIntegrityError, DomainValidationError};
use unicode_normalization::UnicodeNormalization;

/// 複数行自由記述テキスト（メモ・補足等）の既定最大 Unicode スカラー値数。
pub const DEFAULT_MULTILINE_MAX_SCALARS: usize = 10_000;

/// 外部入力の単一行文字列を検証・正規化（Trim + NFC）する。
pub fn normalize_single_line_text(
    raw: &str,
    field: &str,
    max_scalars: usize,
) -> Result<String, DomainValidationError> {
    for ch in raw.chars() {
        if ch == '\0' {
            return Err(DomainValidationError::new(
                field,
                "NUL_BYTE_FORBIDDEN",
                "NUL byte is forbidden",
            ));
        }
        if ch == '\n' || ch == '\r' {
            return Err(DomainValidationError::new(
                field,
                "NEWLINE_FORBIDDEN",
                "newline characters are forbidden in single-line text",
            ));
        }
        if ch.is_control() {
            return Err(DomainValidationError::new(
                field,
                "CONTROL_CHAR_FORBIDDEN",
                "control characters are forbidden in single-line text",
            ));
        }
    }

    let trimmed: &str = raw.trim();
    let normalized: String = trimmed.nfc().collect();
    let scalar_len: usize = normalized.chars().count();

    if scalar_len == 0 {
        return Err(DomainValidationError::new(
            field,
            "EMPTY_TEXT",
            "text must not be empty or whitespace-only",
        ));
    }
    if scalar_len > max_scalars {
        return Err(DomainValidationError::new(
            field,
            "TOO_LONG",
            format!("text length {scalar_len} exceeds maximum {max_scalars} Unicode scalar values"),
        ));
    }

    Ok(normalized)
}

/// DB に保存されている単一行文字列を、自動修復（Trim / NFC）なしで厳格検証する。
pub fn validate_persisted_single_line_text(
    raw: &str,
    source_location: impl Into<String>,
    field: impl Into<String>,
    max_scalars: usize,
) -> Result<String, DataIntegrityError> {
    let source_location: String = source_location.into();
    let field: String = field.into();

    for ch in raw.chars() {
        if ch == '\0' || ch == '\n' || ch == '\r' || ch.is_control() {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "persisted single-line text contains forbidden control or newline character",
            ));
        }
    }

    if raw.trim() != raw {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            "persisted text has untrimmed leading or trailing whitespace",
        ));
    }

    let nfc_normalized: String = raw.nfc().collect();
    if nfc_normalized != raw {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            "persisted text is not in Unicode NFC form",
        ));
    }

    let scalar_len: usize = raw.chars().count();
    if scalar_len == 0 || scalar_len > max_scalars {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            format!("persisted text length {scalar_len} is out of range 1..={max_scalars}"),
        ));
    }

    Ok(raw.to_string())
}

/// 外部入力の複数行文字列を検証・正規化（`\r\n`→`\n`・Trim + NFC）する。
pub fn normalize_multiline_text(
    raw: &str,
    field: &str,
    max_scalars: usize,
) -> Result<String, DomainValidationError> {
    let lf_normalized: String = raw.replace("\r\n", "\n");

    for ch in lf_normalized.chars() {
        if ch == '\0' {
            return Err(DomainValidationError::new(
                field,
                "NUL_BYTE_FORBIDDEN",
                "NUL byte is forbidden",
            ));
        }
        if ch.is_control() && ch != '\n' && ch != '\t' {
            return Err(DomainValidationError::new(
                field,
                "CONTROL_CHAR_FORBIDDEN",
                "control characters other than LF and TAB are forbidden in multiline text",
            ));
        }
    }

    let trimmed: &str = lf_normalized.trim();
    let normalized: String = trimmed.nfc().collect();
    let scalar_len: usize = normalized.chars().count();

    if scalar_len == 0 {
        return Err(DomainValidationError::new(
            field,
            "EMPTY_TEXT",
            "text must not be empty or whitespace-only",
        ));
    }
    if scalar_len > max_scalars {
        return Err(DomainValidationError::new(
            field,
            "TOO_LONG",
            format!("text length {scalar_len} exceeds maximum {max_scalars} Unicode scalar values"),
        ));
    }

    Ok(normalized)
}

/// DB に保存されている複数行文字列を、自動修復なしで厳格検証する。
pub fn validate_persisted_multiline_text(
    raw: &str,
    source_location: impl Into<String>,
    field: impl Into<String>,
    max_scalars: usize,
) -> Result<String, DataIntegrityError> {
    let source_location: String = source_location.into();
    let field: String = field.into();

    for ch in raw.chars() {
        if ch == '\0' || (ch.is_control() && ch != '\n' && ch != '\t') {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "persisted multiline text contains forbidden control character",
            ));
        }
    }

    if raw.trim() != raw {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            "persisted multiline text has untrimmed leading or trailing whitespace",
        ));
    }

    let nfc_normalized: String = raw.nfc().collect();
    if nfc_normalized != raw {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            "persisted multiline text is not in Unicode NFC form",
        ));
    }

    let scalar_len: usize = raw.chars().count();
    if scalar_len == 0 || scalar_len > max_scalars {
        return Err(DataIntegrityError::new(
            source_location,
            field,
            format!("persisted multiline text length {scalar_len} is out of range 1..={max_scalars}"),
        ));
    }

    Ok(raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        normalize_multiline_text, normalize_single_line_text, validate_persisted_multiline_text,
        validate_persisted_single_line_text,
    };
    use crate::error::DataIntegrityError;

    /// NFD 結合文字を NFC へ正規化し、絵文字を保持したまま前後空白を Trim できること
    #[test]
    fn normalizes_nfd_combining_marks_to_nfc_and_trims_spaces() {
        // "か\u{3099}" (NFD: か + 濁点結合文字) -> "が" (NFC)
        let input: &str = "  \u{3000}か\u{3099}蜂蜜🍯  ";
        let normalized: String =
            normalize_single_line_text(input, "name_jp", 1024).expect("valid nfd+emoji");
        assert_eq!(normalized, "が蜂蜜🍯");
    }

    /// 英字の大文字/小文字および全角/半角の区別を維持すること
    #[test]
    fn preserves_case_and_fullwidth_halfwidth_distinction() {
        let a: String = normalize_single_line_text("Acacia1", "f", 64).expect("valid");
        let b: String = normalize_single_line_text("acacia1", "f", 64).expect("valid");
        let c: String = normalize_single_line_text("Ａｃａｃｉａ１", "f", 64).expect("valid");
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    /// 単一行テキストで空文字・空白のみ・改行・NUL・制御文字をすべて拒否すること
    #[test]
    fn rejects_empty_whitespace_newline_nul_and_control_in_single_line() {
        assert_eq!(
            normalize_single_line_text("", "f", 10)
                .expect_err("empty")
                .code,
            "EMPTY_TEXT"
        );
        assert_eq!(
            normalize_single_line_text("   \u{3000} ", "f", 10)
                .expect_err("spaces")
                .code,
            "EMPTY_TEXT"
        );
        assert_eq!(
            normalize_single_line_text("abc\n", "f", 10)
                .expect_err("trailing lf")
                .code,
            "NEWLINE_FORBIDDEN"
        );
        assert_eq!(
            normalize_single_line_text("a\rb", "f", 10)
                .expect_err("cr")
                .code,
            "NEWLINE_FORBIDDEN"
        );
        assert_eq!(
            normalize_single_line_text("a\0b", "f", 10)
                .expect_err("nul")
                .code,
            "NUL_BYTE_FORBIDDEN"
        );
        assert_eq!(
            normalize_single_line_text("a\tb", "f", 10)
                .expect_err("tab")
                .code,
            "CONTROL_CHAR_FORBIDDEN"
        );
        assert_eq!(
            normalize_single_line_text("a\u{0007}b", "f", 10)
                .expect_err("bell")
                .code,
            "CONTROL_CHAR_FORBIDDEN"
        );
    }

    /// DB 読込検証が未 Trim・NFD・制御文字を自動修復せず DataIntegrityError を返すこと
    #[test]
    fn persisted_validator_never_trims_or_normalizes_corrupted_db_strings() {
        let untrimmed: DataIntegrityError =
            validate_persisted_single_line_text(" abc", "tbl", "col", 64)
                .expect_err("untrimmed must fail");
        assert_eq!(untrimmed.source_location, "tbl");

        let nfd: DataIntegrityError =
            validate_persisted_single_line_text("か\u{3099}", "tbl", "col", 64)
                .expect_err("NFD must fail");
        assert_eq!(nfd.field, "col");

        assert!(validate_persisted_single_line_text("a\nb", "tbl", "col", 64).is_err());
        assert!(validate_persisted_single_line_text("a\0b", "tbl", "col", 64).is_err());
        assert!(validate_persisted_single_line_text("", "tbl", "col", 64).is_err());
    }

    /// 複数行テキストが LF と TAB を許容し、NUL や単独 CR を拒否すること
    #[test]
    fn multiline_text_allows_lf_and_tab_but_rejects_nul_and_cr() {
        let normalized: String =
            normalize_multiline_text("  line1\r\n\tline2  ", "memo", 100).expect("valid multiline");
        assert_eq!(normalized, "line1\n\tline2");

        assert_eq!(
            normalize_multiline_text("line1\0line2", "memo", 100)
                .expect_err("nul")
                .code,
            "NUL_BYTE_FORBIDDEN"
        );
        assert_eq!(
            normalize_multiline_text("line1\rline2", "memo", 100)
                .expect_err("bare cr")
                .code,
            "CONTROL_CHAR_FORBIDDEN"
        );

        assert!(validate_persisted_multiline_text("line1\r\nline2", "tbl", "body", 100).is_err());
        assert_eq!(
            validate_persisted_multiline_text("line1\n\tline2", "tbl", "body", 100)
                .expect("valid persisted multiline"),
            "line1\n\tline2"
        );
    }
}
