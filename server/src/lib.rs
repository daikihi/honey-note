//! HoneyNote HTTP サーバーライブラリエントリポイント。
//!
//! 責務:
//! - 既存 v1 バイナリ（`main.rs`）の構造を変更せず、統合テスト（`server/tests/`）および
//!   `main.rs` から `v2` モジュール（`/honey-note/api/v2`）を共通利用できるように公開する。

pub mod v2;
