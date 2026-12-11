//! JST 固定日時および共通クロック（`Clock`）モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は各サブファイルに配置）。

pub mod clock_trait;
pub mod fixed_jst_clock;
pub mod jst_datetime;
pub mod system_jst_clock;

pub use clock_trait::Clock;
pub use fixed_jst_clock::FixedJstClock;
pub use jst_datetime::{jst_offset, JstDateTime, JST_OFFSET_SECONDS};
pub use system_jst_clock::SystemJstClock;
