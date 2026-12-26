//! HoneyNote v2 アプリケーション共有状態（`V2AppState`）。
//!
//! 責務:
//! - v2 専用 `SqlitePool`、共通 JST `Clock`、`OperationLogger`、`TransactionManager`（耐久 `RecoveryJournal` 付き）、
//!   `V2SecurityConfig` を束ね、Actix-web の `web::Data<V2AppState>` として供給する。

use crate::v2::config::V2SecurityConfig;
use actix_web::cookie::Key;
use sqlx::SqlitePool;
use std::sync::Arc;
use v2_core::clock::Clock;
use v2_core::logging::journal::JournalSink;
use v2_core::logging::{EventEnvelope, LogContext, LogEvent, OperationLogger};
use v2_core::persistence::TransactionManager;

/// HoneyNote v2 HTTP 層で共有する依存コンテナ。
#[derive(Clone)]
pub struct V2AppState {
    pool: SqlitePool,
    clock: Arc<dyn Clock>,
    operation_logger: Arc<dyn OperationLogger>,
    transaction_manager: Arc<TransactionManager>,
    security: Arc<V2SecurityConfig>,
    session_key: Key,
    cookie_secure: bool,
}

impl V2AppState {
    /// `V2AppState` を生成し、共通 `TransactionManager` を初期化する。
    pub fn new(
        pool: SqlitePool,
        clock: Arc<dyn Clock>,
        operation_logger: Arc<dyn OperationLogger>,
        recovery_journal: Arc<dyn JournalSink>,
        security: V2SecurityConfig,
        session_key: Key,
        cookie_secure: bool,
    ) -> Self {
        let transaction_manager: Arc<TransactionManager> = Arc::new(TransactionManager::new(
            pool.clone(),
            Arc::clone(&clock),
            Arc::clone(&operation_logger),
            recovery_journal,
        ));
        Self {
            pool,
            clock,
            operation_logger,
            transaction_manager,
            security: Arc::new(security),
            session_key,
            cookie_secure,
        }
    }

    /// v2 専用 SQLite 接続プールへの参照を返す。
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// 共通 JST クロックへの参照を返す。
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// 運用ログ出力先（`OperationLogger`）への参照を返す。
    pub fn operation_logger(&self) -> &Arc<dyn OperationLogger> {
        &self.operation_logger
    }

    /// 共通書き込みトランザクションマネージャへの参照を返す。
    pub fn transaction_manager(&self) -> &Arc<TransactionManager> {
        &self.transaction_manager
    }

    /// セキュリティ設定への参照を返す。
    pub fn security(&self) -> &Arc<V2SecurityConfig> {
        &self.security
    }

    /// v2 専用セッション Cookie の署名・暗号化鍵を返す。
    pub fn session_key(&self) -> &Key {
        &self.session_key
    }

    /// v2 専用セッション Cookie に `Secure` 属性を付与するかどうかを返す。
    pub const fn cookie_secure(&self) -> bool {
        self.cookie_secure
    }

    /// `EventEnvelope` を構築して `OperationLogger` へ記録する。
    ///
    /// - 運用ログ書き込み自体が失敗しても HTTP 応答を偽装・パニックさせず、
    ///   `log::error!`（または独立診断経路）へ最小限の失敗通知のみを行う。
    pub fn record_event(&self, context: LogContext, body: LogEvent) {
        let envelope: EventEnvelope = EventEnvelope::new(self.clock.now(), context, body);
        if let Err(err) = self.operation_logger.record(&envelope) {
            log::error!(
                "failed to record v2 operation log event: kind={:?}",
                err.kind
            );
        }
    }
}
