//! SQLite 接続に対するトランザクション制御ガード（`sqlite3_set_authorizer` / `sqlite3_get_autocommit`）。
//!
//! 責務:
//! - コールバック実行中のみ、その 1 接続のメモリ内コールバックとして `sqlite3_set_authorizer` を設定し、
//!   生 SQL による `BEGIN` / `COMMIT` / `ROLLBACK` / `SAVEPOINT` / `RELEASE` を SQLite エンジン層で
//!   `SQLITE_DENY` として物理拒否する（DB ファイルや他プロセスへのロックは一切発生しない）。
//! - ガード識別子にはヒープポインタではなく整数 ID（`usize`）を使用し、接続ハンドル単位で古い ID を
//!   回収するため、Use-After-Free やメモリリークが構造上起きない。
//! - **キャンセル安全性（#17）:** コールバック待機中に Future がキャンセル／パニックして `clear()` を
//!   経ずに `Drop` された場合でも、SQLx ワーカーに保留中の不正 `COMMIT` が通過しないよう、
//!   `BEGIN` / `COMMIT` / `SAVEPOINT` の拒否を維持しつつ SQLx の自動クリーンアップ用 `ROLLBACK`
//!   のみを許可する降格モード（`DenyExceptRollback`）へ遷移させる。その後、接続がプールへ返却される
//!   際（`after_release`）または次回 `execute_write` 開始時に `clear_connection_authorizer` で完全解除する。
//! - `sqlite3_get_autocommit` により、`INSERT OR ROLLBACK` 等で SQLite がすでに自動ロールバック済みか
//!   どうかを正確に判定する。

use crate::error::{CoreError, DbOperationError};
use libsqlite3_sys::{
    sqlite3_get_autocommit, sqlite3_set_authorizer, SQLITE_DENY, SQLITE_OK, SQLITE_SAVEPOINT,
    SQLITE_TRANSACTION,
};
use sqlx::SqliteConnection;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardMode {
    /// コールバック実行中：`BEGIN` / `COMMIT` / `ROLLBACK` / `SAVEPOINT` をすべて拒否する。
    DenyAllTxControl,
    /// Future キャンセル後の残留保護：`BEGIN` / `COMMIT` / `SAVEPOINT` は拒否し続け、
    /// SQLx の接続後始末が発行する `ROLLBACK` のみ許可する。
    DenyExceptRollback,
}

static NEXT_GUARD_ID: AtomicUsize = AtomicUsize::new(1);
static ARMED_GUARDS: OnceLock<RwLock<HashMap<usize, GuardMode>>> = OnceLock::new();
/// 接続の `sqlite3*` アドレスごとに最後に割り当てた `guard_id` を追跡し、再装着／解除時に古いエントリを回収する。
static CONN_ACTIVE_GUARDS: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();

fn armed_guards() -> &'static RwLock<HashMap<usize, GuardMode>> {
    ARMED_GUARDS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn conn_active_guards() -> &'static Mutex<HashMap<usize, usize>> {
    CONN_ACTIVE_GUARDS.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "C" fn deny_tx_control_authorizer(
    user_data: *mut c_void,
    action_code: c_int,
    arg1: *const c_char,
    _arg2: *const c_char,
    _db_name: *const c_char,
    _trigger_name: *const c_char,
) -> c_int {
    // 通常の DML（SELECT / INSERT / UPDATE / DELETE 等）はロック取得ゼロで即座に SQLITE_OK を返す。
    if action_code != SQLITE_TRANSACTION && action_code != SQLITE_SAVEPOINT {
        return SQLITE_OK;
    }

    let guard_id: usize = user_data as usize;
    let mode: Option<GuardMode> = {
        let guard_map: RwLockReadGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard_map.get(&guard_id).copied()
    };

    match mode {
        None => SQLITE_OK,
        Some(GuardMode::DenyAllTxControl) => SQLITE_DENY,
        Some(GuardMode::DenyExceptRollback) => {
            if action_code == SQLITE_TRANSACTION && !arg1.is_null() {
                // SAFETY: SQLite は SQLITE_TRANSACTION の arg1 として有効な NUL 終端 ASCII 文字列
                // ("BEGIN" / "COMMIT" / "ROLLBACK") を渡す。
                let op_bytes: &[u8] = unsafe { CStr::from_ptr(arg1) }.to_bytes();
                if op_bytes.eq_ignore_ascii_case(b"ROLLBACK") {
                    return SQLITE_OK;
                }
            }
            SQLITE_DENY
        }
    }
}

/// コールバック実行中のみ SQLite 接続上で直接のトランザクション制御 SQL を禁止する RAII ガード。
pub(crate) struct TxControlAuthorizerGuard {
    guard_id: usize,
    conn_key: usize,
    cleared: bool,
}

impl TxControlAuthorizerGuard {
    /// 指定接続に authorizer を装着し、コールバック内からの `COMMIT` / `ROLLBACK` / `SAVEPOINT` を禁止する。
    pub(crate) async fn arm(conn: &mut SqliteConnection) -> Result<Self, CoreError> {
        let guard_id: usize = NEXT_GUARD_ID.fetch_add(1, Ordering::Relaxed);
        {
            let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.insert(guard_id, GuardMode::DenyAllTxControl);
        }

        let mut locked = conn.lock_handle().await.map_err(|err| {
            let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.remove(&guard_id);
            CoreError::from_sqlx(err)
        })?;
        let raw_ptr = locked.as_raw_handle().as_ptr();
        let conn_key: usize = raw_ptr as usize;

        let rc: c_int = unsafe {
            sqlite3_set_authorizer(
                raw_ptr,
                Some(deny_tx_control_authorizer),
                guard_id as *mut c_void,
            )
        };
        if rc != SQLITE_OK {
            let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.remove(&guard_id);
            return Err(CoreError::DbOperation(DbOperationError {
                sqlite_code: None,
                is_busy: false,
                message: format!("failed to install SQLite transaction control authorizer (rc={rc})"),
            }));
        }

        // 同一接続に以前キャンセル残留していたガード ID があればここで確実に回収する。
        let prev_guard_id: Option<usize> = {
            let mut conn_map: MutexGuard<'_, HashMap<usize, usize>> = conn_active_guards()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            conn_map.insert(conn_key, guard_id)
        };
        if let Some(old_id) = prev_guard_id {
            if old_id != guard_id {
                let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                map.remove(&old_id);
            }
        }

        Ok(Self {
            guard_id,
            conn_key,
            cleared: false,
        })
    }

    /// コールバック終了後に SQLx ワーカーの保留中 SQL 完了を待ってからガードを完全解除する。
    ///
    /// コールバック内で SQL Future だけをタイムアウトキャンセルして戻った場合でも、
    /// `conn.lock_handle().await` が戻るまではガード（`DenyAllTxControl`）を維持するため、
    /// ワーカーに残留していた不正 `COMMIT` は確実に `SQLITE_DENY` で拒否される。
    /// また、`lock_handle().await` 待機中に `clear` 自体がキャンセルされた場合も
    /// `self.cleared == false` のまま `Drop` が走り、`DenyExceptRollback` による保護が維持される。
    pub(crate) async fn clear(mut self, conn: &mut SqliteConnection) {
        if let Ok(mut locked) = conn.lock_handle().await {
            unsafe {
                let _ = sqlite3_set_authorizer(
                    locked.as_raw_handle().as_ptr(),
                    None,
                    ptr::null_mut(),
                );
            }
            self.cleared = true;
            remove_guard_entry(self.guard_id, self.conn_key);
        }
    }
}

impl Drop for TxControlAuthorizerGuard {
    fn drop(&mut self) {
        if !self.cleared {
            // キャンセル／パニックで clear() を通らずに Drop された場合はガードを消さず、
            // SQLx ワーカーに残留した不正 COMMIT / SAVEPOINT / BEGIN を拒否し続けつつ
            // SQLx 自動クリーンアップの ROLLBACK のみ許可するモードへ降格させる（#17）。
            let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(mode) = map.get_mut(&self.guard_id) {
                *mode = GuardMode::DenyExceptRollback;
            }
        }
    }
}

/// 指定接続に残留している authorizer を完全解除する（プール返却時・`execute_write` 開始時用）。
pub(crate) async fn clear_connection_authorizer(conn: &mut SqliteConnection) {
    if let Ok(mut locked) = conn.lock_handle().await {
        let raw_ptr = locked.as_raw_handle().as_ptr();
        let conn_key: usize = raw_ptr as usize;
        unsafe {
            let _ = sqlite3_set_authorizer(raw_ptr, None, ptr::null_mut());
        }
        let stale_guard_id: Option<usize> = {
            let mut conn_map: MutexGuard<'_, HashMap<usize, usize>> = conn_active_guards()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            conn_map.remove(&conn_key)
        };
        if let Some(guard_id) = stale_guard_id {
            let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.remove(&guard_id);
        }
    }
}

fn remove_guard_entry(guard_id: usize, conn_key: usize) {
    {
        let mut map: RwLockWriteGuard<'_, HashMap<usize, GuardMode>> = armed_guards()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(&guard_id);
    }
    let mut conn_map: MutexGuard<'_, HashMap<usize, usize>> = conn_active_guards()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if conn_map.get(&conn_key).copied() == Some(guard_id) {
        conn_map.remove(&conn_key);
    }
}

/// 指定の SQLite 接続が現在明示的トランザクション内にあるか（`sqlite3_get_autocommit == 0`）を返す。
pub(crate) async fn is_in_active_transaction(conn: &mut SqliteConnection) -> Result<bool, CoreError> {
    let mut locked = conn.lock_handle().await.map_err(CoreError::from_sqlx)?;
    let autocommit: c_int = unsafe { sqlite3_get_autocommit(locked.as_raw_handle().as_ptr()) };
    Ok(autocommit == 0)
}
