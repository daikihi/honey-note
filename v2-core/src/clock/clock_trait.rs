//! 全レイヤー共通の JST 時刻供給トレイト（`Clock`）。
//!
//! 責務:
//! - ドメイン・永続化・ログ基盤が共通の時刻源から JST（`+09:00`）現在時刻を取得できるようにする。
//! - テスト時に SQLite や Repository をモックせず、決定的な時刻注入（`FixedJstClock`）を行える境界を提供する。

use crate::clock::jst_datetime::JstDateTime;

/// JST（`+09:00`）の現在時刻を返すクロック抽象トレイト。
pub trait Clock: Send + Sync {
    /// ミリ秒精度の現在 JST 日時を返す。
    fn now(&self) -> JstDateTime;
}
