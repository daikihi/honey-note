//! 本番環境用のシステム JST クロック実装（`SystemJstClock`）。

use crate::clock::clock_trait::Clock;
use crate::clock::jst_datetime::JstDateTime;
use chrono::{DateTime, Utc};

/// OS の UTC システムクロックを JST（`+09:00`）へ変換して返す本番用 `Clock` 実装。
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemJstClock;

impl Clock for SystemJstClock {
    fn now(&self) -> JstDateTime {
        let utc_now: DateTime<Utc> = Utc::now();
        JstDateTime::from_utc(utc_now).expect("system clock must be within 0..=9999 JST")
    }
}

#[cfg(test)]
mod tests {
    use super::SystemJstClock;
    use crate::clock::{Clock, JstDateTime, JST_OFFSET_SECONDS};

    /// SystemJstClock が常に +09:00 オフセットの JST 日時を返すこと
    #[test]
    fn system_jst_clock_always_returns_plus_09_00() {
        let clock: SystemJstClock = SystemJstClock;
        let now: JstDateTime = clock.now();
        assert_eq!(
            now.as_datetime().offset().local_minus_utc(),
            JST_OFFSET_SECONDS
        );
        assert!(now.to_rfc3339_millis().ends_with("+09:00"));
    }
}
