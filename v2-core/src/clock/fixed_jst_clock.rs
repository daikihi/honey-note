//! テスト用の決定的 JST クロック実装（`FixedJstClock`）。
//!
//! 責務:
//! - テスト内で時刻を固定・任意ミリ秒／秒だけ進めることで、タイムスタンプ検証を決定的に行う。

use crate::clock::clock_trait::Clock;
use crate::clock::jst_datetime::JstDateTime;
use chrono::Duration;
use std::sync::{Mutex, MutexGuard};

/// 明示的な時刻設定およびステップ進行が可能なテスト用 `Clock` 実装。
#[derive(Debug)]
pub struct FixedJstClock {
    current: Mutex<JstDateTime>,
}

impl FixedJstClock {
    /// 指定された初期 JST 時刻で `FixedJstClock` を生成する。
    pub fn new(initial: JstDateTime) -> Self {
        Self {
            current: Mutex::new(initial),
        }
    }

    /// 現在時刻を `next` に置き換える。
    pub fn set(&self, next: JstDateTime) {
        let mut guard: MutexGuard<'_, JstDateTime> =
            self.current.lock().expect("FixedJstClock mutex poisoned");
        *guard = next;
    }

    /// 現在時刻を `millis` ミリ秒進め、更新後の `JstDateTime` を返す。
    pub fn advance_millis(&self, millis: i64) -> JstDateTime {
        let mut guard: MutexGuard<'_, JstDateTime> =
            self.current.lock().expect("FixedJstClock mutex poisoned");
        let next: JstDateTime = guard
            .checked_add_duration(Duration::milliseconds(millis))
            .expect("FixedJstClock overflow");
        *guard = next;
        next
    }

    /// 現在時刻を `seconds` 秒進め、更新後の `JstDateTime` を返す。
    pub fn advance_seconds(&self, seconds: i64) -> JstDateTime {
        self.advance_millis(seconds * 1000)
    }
}

impl Clock for FixedJstClock {
    fn now(&self) -> JstDateTime {
        let guard: MutexGuard<'_, JstDateTime> =
            self.current.lock().expect("FixedJstClock mutex poisoned");
        *guard
    }
}

#[cfg(test)]
mod tests {
    use super::FixedJstClock;
    use crate::clock::{Clock, JstDateTime};

    /// FixedJstClock が固定時刻を返し、ミリ秒・秒単位で決定的に進められること
    #[test]
    fn fixed_jst_clock_returns_constant_time_and_advances_deterministically() {
        let t0: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 11, 20, 0, 0, 0)
            .expect("valid initial datetime");
        let clock: FixedJstClock = FixedJstClock::new(t0);

        assert_eq!(clock.now(), t0);
        assert_eq!(clock.now(), t0);

        let t1: JstDateTime = clock.advance_millis(250);
        assert_eq!(t1.to_rfc3339_millis(), "2026-12-11T20:00:00.250+09:00");
        assert_eq!(clock.now(), t1);

        let t2: JstDateTime = clock.advance_seconds(65);
        assert_eq!(t2.to_rfc3339_millis(), "2026-12-11T20:01:05.250+09:00");
        assert_eq!(clock.now(), t2);
    }
}
