//! HoneyNote v2 コアライブラリ（`v2-core`）。
//!
//! 責務:
//! - 共通エラー分類とトランザクション最終結果軸の定義（`error`）
//! - JST 固定（`+09:00`）日時型および共通クロック境界（`clock`）
//! - DB 非依存の純粋ドメインモデル（ID・値オブジェクト・Entity・状態遷移）（`domain`）
//! - 構造化ログおよび耐久 RecoveryJournal の書き込み境界（`logging`）
//! - SQLite v2 接続設定・埋め込みマイグレーション・永続化基盤（`persistence`）

pub mod clock;
pub mod domain;
pub mod error;
pub mod logging;
pub mod persistence;
pub mod use_case;
