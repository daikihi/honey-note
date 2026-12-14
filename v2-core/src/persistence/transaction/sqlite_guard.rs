//! SQLite 接続に対するトランザクション制御ガード（`sqlite3_set_authorizer` / `sqlite3_get_autocommit`）。
//!
//! 責務:
//! - コールバック実行中のみ、その 1 接続のメモリ内コールバックとして `sqlite3_set_authorizer` を設定し、
//!   生 SQL による `BEGIN` / `COMMIT` / `ROLLBACK` / `SAVEPOINT` / `RELEASE` を SQLite エンジン層で
//!   `SQLITE_DENY` として物理拒否する（DB ファイルや他プロセスへのロックは一切発生しない）。
//! - ガード識別子にはヒープポインタではなく整数 ID（`usize`）を使用し、RAII `Drop` 時に同期解除する
//!   ため、パニックやキャンセル時でも Use-After-Free・メモリリーク・解除漏れが構造上起きない。
//! - `sqlite3_get_autocommit` により、`INSERT OR ROLLBACK` 等で SQLite がすでに自動ロールバック済みか
//!   どうかを正確に判定する。

use crate::error::{CoreError, DbOperationError};
use libsqlite3_sys::{
    sqlite3_get_autocommit, sqlite3_set_authorizer, SQLITE_DENY, SQLITE_OK, SQLITE_SAVEPOINT,
    SQLITE_TRANSACTION,
};
use sqlx::SqliteConnection;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

static NEXT_GUARD_ID: AtomicUsize = AtomicUsize::new(1);
static ARMED_GUARDS: OnceLock<RwLock<HashSet<usize>>> = OnceLock::new();

fn armed_guards() -> &'static RwLock<HashSet<usize>> {
    ARMED_GUARDS.get_or_init(|| RwLock::new(HashSet::new()))
}

unsafe extern "C" fn deny_tx_control_authorizer(
    user_data: *mut c_void,
    action_code: c_int,
    _arg1: *const c_char,
    _arg2: *const c_char,
    _db_name: *const c_char,
    _trigger_name: *const c_char,
) -> c_int {
    // 通常の DML（SELECT / INSERT / UPDATE / DELETE 等）はロック取得ゼロで即座に SQLITE_OK を返す。
    if action_code != SQLITE_TRANSACTION && action_code != SQLITE_SAVEPOINT {
        return SQLITE_OK;
    }

    let guard_id: usize = user_data as usize;
    let guard_set: RwLockReadGuard<'_, HashSet<usize>> = armed_guards()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard_set.contains(&guard_id) {
        SQLITE_DENY
    } else {
        SQLITE_OK
    }
}

/// コールバック実行中のみ SQLite 接続上で直接のトランザクション制御 SQL を禁止する RAII ガード。
pub(crate) struct TxControlAuthorizerGuard {
    guard_id: usize,
    armed: bool,
}

impl TxControlAuthorizerGuard {
    /// 指定接続に authorizer を装着し、コールバック内からの `COMMIT` / `ROLLBACK` / `SAVEPOINT` を禁止する。
    pub(crate) async fn arm(conn: &mut SqliteConnection) -> Result<Self, CoreError> {
        let guard_id: usize = NEXT_GUARD_ID.fetch_add(1, Ordering::Relaxed);
        {
            let mut set: RwLockWriteGuard<'_, HashSet<usize>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            set.insert(guard_id);
        }

        let mut locked = conn.lock_handle().await.map_err(CoreError::from_sqlx)?;
        let rc: c_int = unsafe {
            sqlite3_set_authorizer(
                locked.as_raw_handle().as_ptr(),
                Some(deny_tx_control_authorizer),
                guard_id as *mut c_void,
            )
        };
        if rc != SQLITE_OK {
            let mut set: RwLockWriteGuard<'_, HashSet<usize>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            set.remove(&guard_id);
            return Err(CoreError::DbOperation(DbOperationError {
                sqlite_code: None,
                is_busy: false,
                message: format!("failed to install SQLite transaction control authorizer (rc={rc})"),
            }));
        }

        Ok(Self {
            guard_id,
            armed: true,
        })
    }

    /// ガードを同期解除する（Drop 時にも必ず呼ばれる）。
    pub(crate) fn disarm(&mut self) {
        if self.armed {
            let mut set: RwLockWriteGuard<'_, HashSet<usize>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            set.remove(&self.guard_id);
            self.armed = false;
        }
    }

    /// ガードを解除し、接続から C authorizer コールバックも取り外す。
    pub(crate) async fn clear(mut self, conn: &mut SqliteConnection) {
        self.disarm();
        if let Ok(mut locked) = conn.lock_handle().await {
            unsafe {
                let _ = sqlite3_set_authorizer(
                    locked.as_raw_handle().as_ptr(),
                    None,
                    ptr::null_mut(),
                );
            }
        }
    }
}

impl Drop for TxControlAuthorizerGuard {
    fn drop(&mut self) {
        self.disarm();
    }
}

/// 指定の SQLite 接続が現在明示的トランザクション内にあるか（`sqlite3_get_autocommit == 0`）を返す。
pub(crate) async fn is_in_active_transaction(conn: &mut SqliteConnection) -> Result<bool, CoreError> {
    let mut locked = conn.lock_handle().await.map_err(CoreError::from_sqlx)?;
    let autocommit: c_int = unsafe { sqlite3_get_autocommit(locked.as_raw_handle().as_ptr()) };
    Ok(autocommit == 0)
}
