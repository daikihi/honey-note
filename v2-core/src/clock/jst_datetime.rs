//! JST 固定（`Asia/Tokyo`, `+09:00`）タイムスタンプ値オブジェクト（`JstDateTime`）。
//!
//! 不変条件（Invariants）:
//! - オフセットは常に `+09:00`（UTC +32,400 秒）で固定される。
//! - 文字列表現はミリ秒固定の正規 RFC3339 形式（`YYYY-MM-DDTHH:MM:SS.sss+09:00`）に統一し、
//!   SQLite の `TEXT` 比較順と時系列順の一致および欠損ないラウンドトリップを保証する。
//! - DB からの読込パース（`from_db_str`）では空白の自動 Trim や非 `+09:00` オフセット（`Z`, `+00:00` 等）の
//!   暗黙変換を行わず、違反はすべて `DataIntegrityError` として拒否する。

use crate::error::DataIntegrityError;
use chrono::{
    DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone,
    Timelike, Utc,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// 日本標準時（JST / `+09:00`）の UTC オフセット秒数。
pub const JST_OFFSET_SECONDS: i32 = 9 * 3600;
/// RFC3339 4 桁年表記で許容する最小年。
pub const JST_YEAR_MIN: i32 = 0;
/// RFC3339 4 桁年表記で許容する最大年。
pub const JST_YEAR_MAX: i32 = 9999;

/// 固定 `+09:00` の `FixedOffset` を返す。
pub fn jst_offset() -> FixedOffset {
    FixedOffset::east_opt(JST_OFFSET_SECONDS).expect("+09:00 is a valid FixedOffset")
}

/// `+09:00` 固定・ミリ秒精度の JST 日時型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JstDateTime(DateTime<FixedOffset>);

impl JstDateTime {
    /// `DateTime<Utc>` を JST（`+09:00`）へ変換し、ミリ秒未満を切り捨てて `JstDateTime` を生成する。
    ///
    /// JST 変換後の年が RFC3339 4 桁範囲（`0..=9999`）外となる場合は `None` を返す。
    pub fn from_utc(utc: DateTime<Utc>) -> Option<Self> {
        let jst: DateTime<FixedOffset> = utc.with_timezone(&jst_offset());
        if !(JST_YEAR_MIN..=JST_YEAR_MAX).contains(&jst.year()) {
            return None;
        }
        Some(Self(truncate_to_millis(jst)))
    }

    /// 年月日時分秒・ミリ秒（年 `0..=9999`・ミリ秒 `0..1000`）から明示的に `JstDateTime` を構築する。
    /// 範囲外・無効な日付・時刻の場合は `None` を返す。
    #[allow(clippy::too_many_arguments)]
    pub fn from_ymd_hms_millis(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        millis: u32,
    ) -> Option<Self> {
        if !(JST_YEAR_MIN..=JST_YEAR_MAX).contains(&year) || millis >= 1000 {
            return None;
        }
        let date: NaiveDate = NaiveDate::from_ymd_opt(year, month, day)?;
        let naive: NaiveDateTime = date.and_hms_milli_opt(hour, minute, second, millis)?;
        let dt: DateTime<FixedOffset> = jst_offset().from_local_datetime(&naive).single()?;
        Some(Self(dt))
    }

    /// DB に保存された JST 日時文字列を自動修復・オフセット変換なしで厳格パースする。
    ///
    /// 以下はすべて `DataIntegrityError` として拒否する:
    /// - 前後の空白文字混入
    /// - `+09:00` 以外のオフセット（`Z`, `+00:00`, `+08:00` 等）
    /// - ミリ秒固定形式（`YYYY-MM-DDTHH:MM:SS.sss+09:00`）と一致しない非正規形式
    pub fn from_db_str(
        raw: &str,
        source_location: impl Into<String>,
        field: impl Into<String>,
    ) -> Result<Self, DataIntegrityError> {
        let source_location: String = source_location.into();
        let field: String = field.into();

        if !raw.ends_with("+09:00") {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "JST timestamp must end with '+09:00' offset",
            ));
        }

        let parsed: DateTime<FixedOffset> = DateTime::parse_from_rfc3339(raw).map_err(|e| {
            DataIntegrityError::new(
                source_location.clone(),
                field.clone(),
                format!("invalid RFC3339 JST timestamp: {e}"),
            )
        })?;

        if parsed.offset().local_minus_utc() != JST_OFFSET_SECONDS {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "timestamp offset must be strictly +09:00",
            ));
        }

        let canonical: String = parsed.to_rfc3339_opts(SecondsFormat::Millis, false);
        if canonical != raw {
            return Err(DataIntegrityError::new(
                source_location,
                field,
                "JST timestamp must use canonical millisecond RFC3339 format (YYYY-MM-DDTHH:MM:SS.sss+09:00)",
            ));
        }

        Ok(Self(parsed))
    }

    /// 正規ミリ秒 RFC3339 文字列（`YYYY-MM-DDTHH:MM:SS.sss+09:00`）へ整形する。
    pub fn to_rfc3339_millis(self) -> String {
        self.0.to_rfc3339_opts(SecondsFormat::Millis, false)
    }

    /// 内部の `DateTime<FixedOffset>`（オフセット `+09:00` 保証済み）を返す。
    pub const fn as_datetime(self) -> DateTime<FixedOffset> {
        self.0
    }

    /// 指定した `Duration` だけ加算した新しい `JstDateTime` をミリ秒精度で返す。
    /// 結果の年が `0..=9999` の範囲を超える場合は `None` を返す。
    pub fn checked_add_duration(self, delta: Duration) -> Option<Self> {
        let shifted: DateTime<FixedOffset> = self.0.checked_add_signed(delta)?;
        if !(JST_YEAR_MIN..=JST_YEAR_MAX).contains(&shifted.year()) {
            return None;
        }
        Some(Self(truncate_to_millis(shifted)))
    }
}

fn truncate_to_millis(dt: DateTime<FixedOffset>) -> DateTime<FixedOffset> {
    let millis_nanos: u32 = (dt.nanosecond() / 1_000_000) * 1_000_000;
    dt.with_nanosecond(millis_nanos)
        .expect("truncated millisecond nanoseconds are always valid")
}

impl fmt::Display for JstDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let formatted: String = self.to_rfc3339_millis();
        f.write_str(&formatted)
    }
}

impl Serialize for JstDateTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let formatted: String = self.to_rfc3339_millis();
        serializer.serialize_str(&formatted)
    }
}

impl<'de> Deserialize<'de> for JstDateTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw: String = String::deserialize(deserializer)?;
        Self::from_db_str(&raw, "serde.JstDateTime", "timestamp").map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{JstDateTime, JST_OFFSET_SECONDS};
    use crate::error::DataIntegrityError;
    use chrono::{DateTime, Duration, TimeZone, Utc};

    /// UTC 時刻をミリ秒精度の JST（+09:00）へ切り捨て変換できること
    #[test]
    fn converts_utc_to_jst_with_millisecond_precision() {
        let utc_base: DateTime<Utc> = Utc
            .with_ymd_and_hms(2026, 12, 11, 11, 30, 45)
            .single()
            .expect("valid utc");
        let utc: DateTime<Utc> = utc_base + Duration::nanoseconds(123_987_654);

        let jst: JstDateTime = JstDateTime::from_utc(utc).expect("within 0..=9999");
        assert_eq!(
            jst.as_datetime().offset().local_minus_utc(),
            JST_OFFSET_SECONDS
        );
        assert_eq!(jst.to_rfc3339_millis(), "2026-12-11T20:30:45.123+09:00");
    }

    /// 正規ミリ秒 JST 文字列および JSON で欠損なく Round-trip すること
    #[test]
    fn round_trips_canonical_jst_string_and_json() {
        let dt: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 11, 0, 30, 0, 450)
            .expect("valid jst datetime");
        let serialized: String = dt.to_rfc3339_millis();
        assert_eq!(serialized, "2026-12-11T00:30:00.450+09:00");

        let parsed: JstDateTime =
            JstDateTime::from_db_str(&serialized, "test", "created_at").expect("parse canonical");
        assert_eq!(parsed, dt);

        let json: String = serde_json::to_string(&dt).expect("serialize");
        assert_eq!(json, "\"2026-12-11T00:30:00.450+09:00\"");
        let from_json: JstDateTime = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(from_json, dt);
    }

    /// +09:00 以外のオフセット（Z・+00:00・+08:00 等）を暗黙変換せず DataIntegrityError で拒否すること
    #[test]
    fn rejects_non_jst_offsets_without_silent_conversion() {
        let invalid_cases: [&str; 5] = [
            "2026-12-11T00:30:00.000Z",
            "2026-12-11T00:30:00.000+00:00",
            "2026-12-11T00:30:00.000+08:00",
            "2026-12-11T00:30:00.000-05:00",
            "2026-12-11T00:30:00.000+09:30",
        ];

        for invalid in invalid_cases {
            let err: DataIntegrityError = JstDateTime::from_db_str(invalid, "users", "created_at")
                .expect_err("non-+09:00 offset must fail");
            assert_eq!(err.source_location, "users");
            assert_eq!(err.field, "created_at");
        }
    }

    /// 前後空白やミリ秒固定でない非正規フォーマットを DB 読込時に拒否すること
    #[test]
    fn rejects_whitespace_and_non_millisecond_formats_from_db() {
        let invalid_cases: [&str; 7] = [
            " 2026-12-11T00:30:00.000+09:00",
            "2026-12-11T00:30:00.000+09:00 ",
            "2026-12-11T00:30:00+09:00",
            "2026-12-11T00:30:00.1+09:00",
            "2026-12-11T00:30:00.123456+09:00",
            "2026-12-11 00:30:00.000+09:00",
            "not-a-timestamp",
        ];

        for invalid in invalid_cases {
            assert!(
                JstDateTime::from_db_str(invalid, "honey_bottles", "updated_at").is_err(),
                "expected rejection for '{invalid}'"
            );
        }
    }

    /// ミリ秒固定の RFC3339 文字列の辞書順が時系列順と一致すること
    #[test]
    fn lexicographical_order_matches_chronological_order() {
        let earlier: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 11, 20, 30, 0, 99).expect("valid earlier");
        let later: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 11, 20, 30, 0, 100).expect("valid later");
        assert!(earlier < later);
        assert!(earlier.to_rfc3339_millis() < later.to_rfc3339_millis());
    }

    /// 年 0..=9999 の境界内は往復でき、範囲外（-1 / 10000 / 9999年からの加算・UTC変換超過）を拒否すること
    #[test]
    fn enforces_four_digit_year_bounds_across_all_constructors() {
        let min_dt: JstDateTime =
            JstDateTime::from_ymd_hms_millis(0, 1, 1, 0, 0, 0, 0).expect("year 0 valid");
        assert_eq!(
            JstDateTime::from_db_str(&min_dt.to_rfc3339_millis(), "t", "ts").expect("parse year 0"),
            min_dt
        );

        let max_dt: JstDateTime =
            JstDateTime::from_ymd_hms_millis(9999, 12, 31, 23, 59, 59, 999).expect("year 9999");
        assert_eq!(
            JstDateTime::from_db_str(&max_dt.to_rfc3339_millis(), "t", "ts")
                .expect("parse year 9999"),
            max_dt
        );

        assert!(JstDateTime::from_ymd_hms_millis(-1, 12, 31, 23, 59, 59, 0).is_none());
        assert!(JstDateTime::from_ymd_hms_millis(10_000, 1, 1, 0, 0, 0, 0).is_none());
        assert!(max_dt.checked_add_duration(Duration::milliseconds(1)).is_none());
        assert!(min_dt.checked_add_duration(Duration::milliseconds(-1)).is_none());

        // UTC 9999-12-31T20:00:00Z は JST では 10000-01-01T05:00:00+09:00 となるため None。
        let utc_overflow: DateTime<Utc> = Utc
            .with_ymd_and_hms(9999, 12, 31, 20, 0, 0)
            .single()
            .expect("valid utc");
        assert!(JstDateTime::from_utc(utc_overflow).is_none());
    }
}
