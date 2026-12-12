//! 購入日（`PurchaseDate`, 日付のみ `YYYY-MM-DD`）。
//!
//! 不変条件（Invariants、設計仕様 §3.1・§3.2）:
//! - 実在する年月日（`chrono::NaiveDate`）のみを保持し、時刻（`00:00:00` や `+09:00`）は絶対に混入させない。
//! - 文字列パース時は厳格な 10 文字 `YYYY-MM-DD` 形式のみ受理する。
//! - 未来の購入日であってもドメインエラーにはしない（UI 警告は別責務）。

use crate::error::{DataIntegrityError, DomainValidationError};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// `YYYY-MM-DD`（10 文字）で表現可能な最小年。
pub const PURCHASE_DATE_YEAR_MIN: i32 = 0;
/// `YYYY-MM-DD`（10 文字）で表現可能な最大年。
pub const PURCHASE_DATE_YEAR_MAX: i32 = 9999;

/// 購入日を表す日付専用値オブジェクト（`YYYY-MM-DD`、時刻なし）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PurchaseDate(NaiveDate);

impl PurchaseDate {
    /// `NaiveDate` から `PurchaseDate` を生成する（年が `0..=9999` の範囲外は `DomainValidationError`）。
    pub fn from_naive_date(date: NaiveDate) -> Result<Self, DomainValidationError> {
        let year: i32 = date.year();
        if !(PURCHASE_DATE_YEAR_MIN..=PURCHASE_DATE_YEAR_MAX).contains(&year) {
            return Err(DomainValidationError::new(
                "purchased_on",
                "YEAR_OUT_OF_RANGE",
                format!(
                    "purchased_on year must be in {PURCHASE_DATE_YEAR_MIN}..={PURCHASE_DATE_YEAR_MAX}, got {year}"
                ),
            ));
        }
        Ok(Self(date))
    }

    /// 年月日から `PurchaseDate` を生成する（年が `0..=9999` 範囲外または存在しない日付は `DomainValidationError`）。
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Result<Self, DomainValidationError> {
        if !(PURCHASE_DATE_YEAR_MIN..=PURCHASE_DATE_YEAR_MAX).contains(&year) {
            return Err(DomainValidationError::new(
                "purchased_on",
                "YEAR_OUT_OF_RANGE",
                format!(
                    "purchased_on year must be in {PURCHASE_DATE_YEAR_MIN}..={PURCHASE_DATE_YEAR_MAX}, got {year}"
                ),
            ));
        }
        let date: NaiveDate = NaiveDate::from_ymd_opt(year, month, day).ok_or_else(|| {
            DomainValidationError::new(
                "purchased_on",
                "INVALID_DATE",
                format!("invalid calendar date: {year:04}-{month:02}-{day:02}"),
            )
        })?;
        Ok(Self(date))
    }

    /// 外部入力文字列を厳格な `YYYY-MM-DD`（10 文字、時刻なし）としてパースする。
    pub fn from_input_str(raw: &str) -> Result<Self, DomainValidationError> {
        let date: NaiveDate = parse_strict_yyyy_mm_dd(raw).map_err(|reason| {
            DomainValidationError::new("purchased_on", "INVALID_DATE_FORMAT", reason)
        })?;
        Ok(Self(date))
    }

    /// DB カラム文字列から自動修復なしで厳格復元する（時刻混入・空白混入等は `DataIntegrityError`）。
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let date: NaiveDate = parse_strict_yyyy_mm_dd(raw)
            .map_err(|reason| DataIntegrityError::new(source_location, field, reason))?;
        Ok(Self(date))
    }

    /// 内部の `NaiveDate` を返す。
    pub const fn as_naive_date(self) -> NaiveDate {
        self.0
    }

    /// 正規 `YYYY-MM-DD` 文字列へ整形する。
    pub fn to_yyyy_mm_dd(self) -> String {
        self.0.format("%Y-%m-%d").to_string()
    }
}

fn parse_strict_yyyy_mm_dd(raw: &str) -> Result<NaiveDate, String> {
    if raw.len() != 10 {
        return Err(format!(
            "purchased_on must be exact 10-char YYYY-MM-DD without time component, got len {}",
            raw.len()
        ));
    }
    let bytes: &[u8] = raw.as_bytes();
    let valid_shape: bool = bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    if !valid_shape {
        return Err("purchased_on must match strict YYYY-MM-DD format".to_string());
    }
    let parsed: NaiveDate = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map_err(|e| format!("invalid calendar date '{raw}': {e}"))?;
    if parsed.format("%Y-%m-%d").to_string() != raw {
        return Err("purchased_on is not in canonical YYYY-MM-DD format".to_string());
    }
    Ok(parsed)
}

impl fmt::Display for PurchaseDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let formatted: String = self.to_yyyy_mm_dd();
        f.write_str(&formatted)
    }
}

impl Serialize for PurchaseDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let formatted: String = self.to_yyyy_mm_dd();
        serializer.serialize_str(&formatted)
    }
}

impl<'de> Deserialize<'de> for PurchaseDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_input_str(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::PurchaseDate;

    /// うるう年・非うるう年の厳密判定および未来日の許容・Round-trip を検証すること
    #[test]
    fn handles_leap_year_and_future_dates_and_round_trips() {
        let leap: PurchaseDate = PurchaseDate::from_input_str("2024-02-29").expect("leap day");
        assert_eq!(leap.to_yyyy_mm_dd(), "2024-02-29");
        assert_eq!(
            PurchaseDate::from_db_str("2024-02-29", "honey_bottles", "purchased_on")
                .expect("db leap"),
            leap
        );

        // 2025 年はうるう年ではないため拒否。
        assert!(PurchaseDate::from_input_str("2025-02-29").is_err());

        // 未来日もドメインエラーにしない。
        let future: PurchaseDate =
            PurchaseDate::from_input_str("2099-12-31").expect("future date allowed");
        assert_eq!(future.to_yyyy_mm_dd(), "2099-12-31");
    }

    /// 時刻付き文字列・空白混入・スラッシュ区切り等の非正規購入日をすべて拒否すること
    #[test]
    fn rejects_time_components_whitespace_and_invalid_formats() {
        let invalid_cases: [&str; 6] = [
            "2026-12-11T00:00:00",
            "2026-12-11T00:00:00+09:00",
            "2026-12-11 00:00:00",
            " 2026-12-11",
            "2026-1-5",
            "2026/12/11",
        ];
        for invalid in invalid_cases {
            assert!(
                PurchaseDate::from_input_str(invalid).is_err(),
                "input must reject '{invalid}'"
            );
            assert!(
                PurchaseDate::from_db_str(invalid, "honey_bottles", "purchased_on").is_err(),
                "db loader must reject '{invalid}'"
            );
        }
    }

    /// from_ymd および from_naive_date が年 0..=9999 を往復許容し、10000 年・負の年を拒否すること
    #[test]
    fn enforces_four_digit_year_bounds_on_all_constructors() {
        let max_date: PurchaseDate = PurchaseDate::from_ymd(9999, 12, 31).expect("9999 valid");
        assert_eq!(max_date.to_yyyy_mm_dd(), "9999-12-31");
        assert_eq!(
            PurchaseDate::from_db_str(&max_date.to_yyyy_mm_dd(), "honey_bottles", "purchased_on")
                .expect("9999 db round-trip"),
            max_date
        );

        let naive_10000: chrono::NaiveDate =
            chrono::NaiveDate::from_ymd_opt(10_000, 1, 1).expect("chrono allows 10000");
        assert!(PurchaseDate::from_naive_date(naive_10000).is_err());
        assert!(PurchaseDate::from_ymd(10_000, 1, 1).is_err());

        let naive_neg: chrono::NaiveDate =
            chrono::NaiveDate::from_ymd_opt(-1, 12, 31).expect("chrono allows -1");
        assert!(PurchaseDate::from_naive_date(naive_neg).is_err());
        assert!(PurchaseDate::from_ymd(-1, 12, 31).is_err());
    }
}
