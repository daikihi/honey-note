//! 正規化済み Command の Canonical Fingerprint 計算および型定義。
//!
//! 責務・不変条件（Phase 0 §13.3）:
//! - 固定フィールド順の正規化済み構造体を UTF-8 JSON バイト列へ直列化し、
//!   SHA-256（小文字 16 進 64 文字）の `CommandFingerprint` を決定的に算出する。
//! - `FINGERPRINT_VERSION_V1 = 1` を `idempotency_keys.fingerprint_version` へ保存し、
//!   将来の計算方式変更を安全に区別できるようにする。
//! - DB 読込時は自動小文字化や Trim を行わず、64 文字の小文字 16 進でない場合は
//!   `DataIntegrityError` で拒否する。

use crate::error::{CoreError, DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

/// Canonical Fingerprint 計算仕様の現行バージョン（v1）。
pub const FINGERPRINT_VERSION_V1: u32 = 1;

/// 正規化済み Command の SHA-256 フィンガープリント（小文字 16 進 64 文字）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandFingerprint(String);

impl CommandFingerprint {
    /// 固定フィールド順の正規化構造体から SHA-256 フィンガープリント（v1）を算出する。
    pub fn compute_v1<T: Serialize>(canonical: &T) -> Result<Self, CoreError> {
        let json_bytes: Vec<u8> = serde_json::to_vec(canonical).map_err(|err| {
            DomainValidationError::new(
                "command",
                "CANONICAL_SERIALIZATION_FAILED",
                format!("failed to serialize canonical command: {err}"),
            )
        })?;
        let digest = Sha256::digest(&json_bytes);
        let hex_str: String = hex::encode(digest);
        Ok(Self(hex_str))
    }

    /// DB 保存値から自動修復せず厳格検証して `CommandFingerprint` を復元する。
    pub fn from_db_str(
        raw: &str,
        source_location: &str,
        field: &str,
    ) -> Result<Self, DataIntegrityError> {
        if raw.len() != 64 || !raw.bytes().all(|b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "command_fingerprint must be 64 lowercase hexadecimal characters",
            ));
        }
        Ok(Self(raw.to_string()))
    }

    /// 64 文字の小文字 16 進文字列スライスを返す。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommandFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandFingerprint, FINGERPRINT_VERSION_V1};
    use serde::Serialize;

    #[derive(Serialize)]
    struct SampleCanonical {
        operation: &'static str,
        variant_id: i64,
        quantity: u32,
    }

    /// 同一正規化構造体から毎回同一の 64 文字小文字 hex SHA-256 が算出され、値差異で異なること
    #[test]
    fn computes_deterministic_sha256_hex_fingerprint() {
        assert_eq!(FINGERPRINT_VERSION_V1, 1);
        let a: CommandFingerprint = CommandFingerprint::compute_v1(&SampleCanonical {
            operation: "CreateHoneyBottles",
            variant_id: 10,
            quantity: 2,
        })
        .expect("compute a");
        let a2: CommandFingerprint = CommandFingerprint::compute_v1(&SampleCanonical {
            operation: "CreateHoneyBottles",
            variant_id: 10,
            quantity: 2,
        })
        .expect("compute a2");
        let b: CommandFingerprint = CommandFingerprint::compute_v1(&SampleCanonical {
            operation: "CreateHoneyBottles",
            variant_id: 10,
            quantity: 3,
        })
        .expect("compute b");

        assert_eq!(a, a2);
        assert_ne!(a, b);
        assert_eq!(a.as_str().len(), 64);
        assert!(a
            .as_str()
            .bytes()
            .all(|byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
    }

    /// DB 読込時に大文字 hex や長さ不正を自動修復せず DataIntegrityError で拒否すること
    #[test]
    fn rejects_invalid_persisted_fingerprint_without_repair() {
        let valid: String = "a".repeat(64);
        assert!(CommandFingerprint::from_db_str(&valid, "idempotency_keys", "fp").is_ok());

        let upper: String = "A".repeat(64);
        assert!(CommandFingerprint::from_db_str(&upper, "idempotency_keys", "fp").is_err());
        assert!(CommandFingerprint::from_db_str("abc", "idempotency_keys", "fp").is_err());
        let non_hex: String = "g".repeat(64);
        assert!(CommandFingerprint::from_db_str(&non_hex, "idempotency_keys", "fp").is_err());
    }
}
