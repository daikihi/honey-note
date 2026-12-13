//! 統合テスト用の決定的 JST クロック生成ヘルパー。

#![allow(dead_code)]

use std::sync::Arc;
use v2_core::clock::{FixedJstClock, JstDateTime};

/// `2026-12-11T12:00:00.000+09:00` で初期化された共有 `FixedJstClock` を返す。
pub fn default_test_clock() -> Arc<FixedJstClock> {
    clock_at(2026, 12, 11, 12, 0, 0, 0)
}

/// 指定した JST 年月日時分秒・ミリ秒で初期化された共有 `FixedJstClock` を返す。
#[allow(clippy::too_many_arguments)]
pub fn clock_at(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
) -> Arc<FixedJstClock> {
    let dt: JstDateTime =
        JstDateTime::from_ymd_hms_millis(year, month, day, hour, minute, second, millis)
            .expect("valid test JST timestamp");
    Arc::new(FixedJstClock::new(dt))
}
