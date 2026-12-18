//! リポジトリモジュール（`persistence::repository`）の公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 集約/リソース = 1 ファイルで配置）。

pub mod user_repo;

pub use user_repo::UserRepository;
