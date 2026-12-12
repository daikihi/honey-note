//! `v2-core` ビルドスクリプト。
//!
//! 責務:
//! - `sqlx::migrate!("../resources/db_v2/migrations")` は既存 SQL の変更は追跡するが、
//!   ディレクトリ内への新規マイグレーション SQL ファイル追加を差分ビルドで追跡しないため、
//!   ディレクトリ自体の変更を Cargo に通知して埋め込みマイグレーション一覧の鮮度を保証する。

fn main() {
    println!("cargo:rerun-if-changed=../resources/db_v2/migrations");
}
