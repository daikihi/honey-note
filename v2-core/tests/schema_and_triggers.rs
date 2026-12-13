//! HoneyNote v2 SQLite スキーマ・PRAGMA・監査トリガーの Layer 2 統合テスト。
//!
//! 検証対象:
//! - T-01: `journal_mode=WAL`, `synchronous=FULL`, `foreign_keys=ON`, `busy_timeout=5000`,
//!         全テーブル `STRICT` 型検証（`3091` / `20`）、FK 制約、都道府県テーブル制約、
//!         `CASCADE`/`SET NULL` および UTC `CURRENT_TIMESTAMP` の全面排除、空観察禁止。
//! - T-02: 全 18 業務テーブルの `PRAGMA table_info` ⇔ 監査トリガー（`AFTER INSERT / UPDATE / DELETE`）
//!         自動構造照合、意図的 1 カラム追加による乖離検知の自己検証、未分類テーブル検知、
//!         単一 PK／複合 PK の実変更捕捉、`replay_mode = 1` 抑制。

mod common;

use common::TestDb;
use serde_json::{Map, Value};
use sqlx::pool::PoolConnection;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, SqlitePool};
use std::collections::{BTreeSet, HashMap};
use v2_core::error::{CoreError, DbConstraintKind, SqliteErrorCode};
use v2_core::persistence::{
    apply_v2_migrations, connect_pool, inspect_pragmas, SqlitePragmaSnapshot, V2SqliteConfig,
};
use std::time::Duration;
use tempfile::TempDir;

/// INSERT / UPDATE / DELETE 監査トリガーの設置が必須となる 18 業務・永続化テーブル。
const AUDITED_TABLES: &[&str] = &[
    "users",
    "beekeepers",
    "flowers",
    "flower_aliases",
    "flower_colors",
    "flower_origin_regions",
    "flower_bloom_months",
    "honey_products",
    "honey_product_flowers",
    "honey_product_variants",
    "honey_bottles",
    "honey_bottle_product_snapshots",
    "honey_bottle_flowers",
    "honey_observations",
    "honey_bottle_memos",
    "user_bottle_sequences",
    "db_transactions",
    "idempotency_keys",
];

/// 監査トリガーの対象外として明示分類されている 4 テーブル。
const EXCLUDED_TABLES: &[&str] = &[
    "prefectures",
    "tx_runtime_context",
    "tx_change_buffer",
    "applied_recovery_transactions",
];

// =============================================================================
// T-01: SQLite PRAGMA・STRICT・外部キー・都道府県テーブル・禁止構文の検証
// =============================================================================

/// [T-01] SQLite 接続時に journal_mode=WAL・synchronous=FULL・foreign_keys=ON・busy_timeout=5000 が有効になること
#[tokio::test]
async fn verify_sqlite_pragmas_wal_full_fk_and_busy_timeout() {
    let db: TestDb = TestDb::new().await;
    let pragmas: SqlitePragmaSnapshot = inspect_pragmas(&db.pool).await.expect("inspect pragmas");

    assert_eq!(pragmas.journal_mode, "wal");
    assert_eq!(pragmas.synchronous, 2, "synchronous must be FULL (2)");
    assert!(pragmas.foreign_keys, "foreign_keys must be ON");
    assert_eq!(pragmas.busy_timeout_ms, 5_000);
}

/// [T-01] 全テーブルが PRAGMA table_list 上で strict = 1 であり、型不一致（3091 / 20）を拒否すること
#[tokio::test]
async fn verify_all_tables_are_strict_and_reject_type_mismatch() {
    let db: TestDb = TestDb::new().await;

    // 1. PRAGMA table_list の strict 列で実属性を直接検証する（DDL 文字列検索の誤通過を防止）。
    let rows: Vec<SqliteRow> = sqlx::query(
        "SELECT name, strict FROM pragma_table_list \
         WHERE schema = 'main' AND type = 'table' \
           AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' \
         ORDER BY name",
    )
    .fetch_all(&db.pool)
    .await
    .expect("list tables via pragma_table_list");

    assert_eq!(rows.len(), AUDITED_TABLES.len() + EXCLUDED_TABLES.len());
    for row in rows {
        let name: String = row.get("name");
        let strict: i64 = row.get("strict");
        assert_eq!(
            strict, 1,
            "table '{name}' must have SQLite STRICT attribute (strict = 1)"
        );
    }

    // 2. 非 PK の INTEGER カラムへ TEXT を挿入した場合、SQLite STRICT 制約違反
    //    （SQLITE_CONSTRAINT_DATATYPE: extended=3091, primary=19）になることを確認する。
    let ts: &str = "2026-12-11T12:00:00.000+09:00";
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('strict_user', 'strict_e', 'strict_p', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert user");

    let strict_err: sqlx::Error = sqlx::query(
        "INSERT INTO beekeepers (owner_user_id, name_jp, founding_year, created_at, updated_at) \
         VALUES (?, 'Strict Apiary', 'not-an-integer', ?, ?)",
    )
    .bind(user_id)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("STRICT table must reject TEXT in non-PK INTEGER column");

    let strict_core_err: CoreError = CoreError::from_sqlx(strict_err);
    match strict_core_err {
        CoreError::DbConstraint(c) => {
            assert_eq!(c.kind, DbConstraintKind::DatatypeMismatch);
            let code: SqliteErrorCode = c.sqlite_code.expect("SQLite code must be preserved");
            assert_eq!(code.extended_code, 3091);
            assert_eq!(code.primary_code, 19);
        }
        other => panic!("expected DbConstraint(DatatypeMismatch / 3091), got {other:?}"),
    }

    // 3. INTEGER PRIMARY KEY への TEXT 挿入（SQLITE_MISMATCH = 20）も
    //    DbOperationError ではなく DbConstraintError(DatatypeMismatch) へ分類されることを確認する。
    let pk_err: sqlx::Error = sqlx::query(
        "INSERT INTO users (id, username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('not-an-integer', 'alice', 'hash1', 'pw1', ?, ?)",
    )
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("INTEGER PRIMARY KEY must reject non-integer value");

    let pk_core_err: CoreError = CoreError::from_sqlx(pk_err);
    match pk_core_err {
        CoreError::DbConstraint(c) => {
            assert_eq!(c.kind, DbConstraintKind::DatatypeMismatch);
            let code: SqliteErrorCode = c.sqlite_code.expect("SQLite code must be preserved");
            assert_eq!(code.primary_code, 20);
        }
        other => panic!("expected DbConstraint(DatatypeMismatch / 20), got {other:?}"),
    }
}

/// [T-01] 存在しない親 ID を参照する挿入が外部キー制約違反（ForeignKey）として拒否されること
#[tokio::test]
async fn verify_foreign_key_enforcement_rejects_missing_parent() {
    let db: TestDb = TestDb::new().await;

    let err: sqlx::Error = sqlx::query(
        "INSERT INTO beekeepers (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (999999, 'Unknown Owner Apiary', '2026-12-11T12:00:00.000+09:00', '2026-12-11T12:00:00.000+09:00')",
    )
    .execute(&db.pool)
    .await
    .expect_err("missing owner_user_id must fail foreign key check");

    let core_err: CoreError = CoreError::from_sqlx(err);
    match core_err {
        CoreError::DbConstraint(c) => {
            assert_eq!(c.kind, DbConstraintKind::ForeignKey);
            let code: SqliteErrorCode = c.sqlite_code.expect("SQLite code must be preserved");
            assert!(code.is_constraint());
        }
        other => panic!("expected DbConstraint(ForeignKey), got {other:?}"),
    }
}

/// [T-01] prefectures は初期 0 件・CHECK (id >= 1) 強制（上限 47 固定なし）・監査トリガー対象外であること
#[tokio::test]
async fn verify_prefectures_table_constraints_and_audit_exclusion() {
    let db: TestDb = TestDb::new().await;

    // マイグレーション直後は 0 件（都道府県データは専用バッチで投入する設計）。
    let initial_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prefectures")
        .fetch_one(&db.pool)
        .await
        .expect("count prefectures");
    assert_eq!(initial_count, 0);

    // id = 0 は CHECK (id >= 1) により拒否される。
    let zero_err: sqlx::Error = sqlx::query(
        "INSERT INTO prefectures (id, name_jp, name_en) VALUES (0, '無効', 'invalid')",
    )
    .execute(&db.pool)
    .await
    .expect_err("prefectures.id = 0 must violate CHECK (id >= 1)");
    match CoreError::from_sqlx(zero_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Check),
        other => panic!("expected DbConstraint(Check), got {other:?}"),
    }

    // 上限 47 に縛られず id >= 1 の正整数（例: 1 や 48）を投入・更新・削除でき、監査バッファも汚れない。
    sqlx::query(
        "INSERT INTO prefectures (id, name_jp, name_en) VALUES (1, '北海道', 'hokkaido'), (48, '将来拡張', 'future')",
    )
    .execute(&db.pool)
    .await
    .expect("insert prefectures");

    let buffer_count_after_insert: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .expect("count tx_change_buffer after insert");
    assert_eq!(
        buffer_count_after_insert, 0,
        "prefectures INSERT must not write to tx_change_buffer"
    );

    sqlx::query("UPDATE prefectures SET name_jp = '将来拡張改', name_en = 'future_v2' WHERE id = 48")
        .execute(&db.pool)
        .await
        .expect("update prefectures");

    let buffer_count_after_update: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .expect("count tx_change_buffer after update");
    assert_eq!(
        buffer_count_after_update, 0,
        "prefectures UPDATE must not write to tx_change_buffer"
    );

    sqlx::query("DELETE FROM prefectures WHERE id = 48")
        .execute(&db.pool)
        .await
        .expect("delete prefectures");

    let buffer_count_after_delete: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .expect("count tx_change_buffer after delete");
    assert_eq!(
        buffer_count_after_delete, 0,
        "prefectures DELETE must not write to tx_change_buffer"
    );
}

/// [T-01] どの外部キーにも ON DELETE CASCADE / SET NULL が設定されていないこと
#[tokio::test]
async fn verify_no_foreign_key_uses_cascade_or_set_null() {
    let db: TestDb = TestDb::new().await;

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master \
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations'",
    )
    .fetch_all(&db.pool)
    .await
    .expect("list tables");

    for table in tables {
        let query: String = format!("PRAGMA foreign_key_list(\"{table}\")");
        let fks: Vec<SqliteRow> = sqlx::query(&query)
            .fetch_all(&db.pool)
            .await
            .expect("foreign_key_list");

        for fk in fks {
            let on_update: String = fk.get("on_update");
            let on_delete: String = fk.get("on_delete");
            assert_eq!(
                on_update.to_ascii_uppercase(),
                "NO ACTION",
                "table '{table}' must not use ON UPDATE {on_update}"
            );
            assert_eq!(
                on_delete.to_ascii_uppercase(),
                "NO ACTION",
                "table '{table}' must not use ON DELETE {on_delete}"
            );
        }
    }
}

/// [T-01] UTC の CURRENT_TIMESTAMP を使うトリガーやデフォルト値が存在しないこと
#[tokio::test]
async fn verify_no_utc_current_timestamp_triggers_or_defaults_exist() {
    let db: TestDb = TestDb::new().await;

    let objects: Vec<SqliteRow> = sqlx::query(
        "SELECT type, name, sql FROM sqlite_master \
         WHERE name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' AND sql IS NOT NULL",
    )
    .fetch_all(&db.pool)
    .await
    .expect("list schema objects");

    for obj in objects {
        let obj_type: String = obj.get("type");
        let name: String = obj.get("name");
        let sql: String = obj.get("sql");
        assert!(
            !sql.to_ascii_uppercase().contains("CURRENT_TIMESTAMP"),
            "{obj_type} '{name}' must not use UTC CURRENT_TIMESTAMP"
        );
    }
}

/// [T-01] すべての観察属性と memo が NULL の空観察が CHECK 制約で拒否され、メモのみ観察は許可されること
#[tokio::test]
async fn verify_empty_honey_observation_is_rejected_by_check_constraint() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-11T12:00:00.000+09:00";

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('obs_user', 'obs_email_hash', 'obs_pw_hash', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert user");

    let product_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'アカシア蜂蜜', ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert product");

    let variant_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert variant");

    let bottle_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_bottles (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_id)
    .bind(variant_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert bottle");

    // 観察属性と memo がすべて NULL の空観察は CHECK 制約で拒否される。
    let err: sqlx::Error = sqlx::query(
        "INSERT INTO honey_observations (honey_bottle_id, owner_user_id, observed_at, created_at) \
         VALUES (?, ?, ?, ?)",
    )
    .bind(bottle_id)
    .bind(user_id)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("empty observation must fail CHECK constraint");

    match CoreError::from_sqlx(err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Check),
        other => panic!("expected DbConstraint(Check), got {other:?}"),
    }

    // メモのみの観察は許容される。
    sqlx::query(
        "INSERT INTO honey_observations (honey_bottle_id, owner_user_id, observed_at, memo, created_at) \
         VALUES (?, ?, ?, 'Light floral notes', ?)",
    )
    .bind(bottle_id)
    .bind(user_id)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("memo-only observation must succeed");
}

// =============================================================================
// T-02: PRAGMA table_info ⇔ 監査トリガー自動構造照合および乖離検知の自己検証
// =============================================================================

/// [T-02] 全 18 業務テーブルの PRAGMA table_info カラム集合と INSERT/UPDATE/DELETE 監査トリガーが完全一致すること
#[tokio::test]
async fn verify_all_audited_tables_match_pragma_table_info_and_triggers() {
    let db: TestDb = TestDb::new().await;
    let result: Result<(), Vec<String>> = verify_audit_triggers_match_schema(&db.pool).await;
    if let Err(errors) = result {
        panic!(
            "schema <-> audit trigger drift detected:\n{}",
            errors.join("\n")
        );
    }
}

/// [T-02 自己検証] テーブルへ 1 カラム追加してトリガー未更新にした際、照合テストが確実に失敗を検知すること
#[tokio::test]
async fn detect_single_column_drift_between_schema_and_audit_triggers() {
    let db: TestDb = TestDb::new().await;

    // 監査トリガーを更新せず意図的に 1 カラム追加し、照合関数が確実に落ちることを検証する。
    sqlx::query("ALTER TABLE honey_bottles ADD COLUMN untracked_drift_col TEXT NULL")
        .execute(&db.pool)
        .await
        .expect("alter table to inject drift");

    let errors: Vec<String> = verify_audit_triggers_match_schema(&db.pool)
        .await
        .expect_err("1-column drift MUST fail trigger verification");

    let joined: String = errors.join("\n");
    assert!(
        joined.contains("honey_bottles"),
        "error must identify table 'honey_bottles': {joined}"
    );
    assert!(
        joined.contains("untracked_drift_col"),
        "error must identify drifted column 'untracked_drift_col': {joined}"
    );
    assert!(
        joined.contains("audit_honey_bottles_insert")
            && joined.contains("audit_honey_bottles_update")
            && joined.contains("audit_honey_bottles_delete"),
        "error must flag insert, update, and delete triggers: {joined}"
    );
}

/// [T-02 自己検証] 監査対象・対象外のどちらにも未登録の新規テーブル追加を確実に検知すること
#[tokio::test]
async fn detect_unclassified_new_table_in_schema_audit_check() {
    let db: TestDb = TestDb::new().await;

    sqlx::query("CREATE TABLE rogue_untracked_table (id INTEGER PRIMARY KEY) STRICT")
        .execute(&db.pool)
        .await
        .expect("create untracked table");

    let errors: Vec<String> = verify_audit_triggers_match_schema(&db.pool)
        .await
        .expect_err("unclassified table MUST fail schema audit check");

    let joined: String = errors.join("\n");
    assert!(
        joined.contains("rogue_untracked_table"),
        "error must flag unclassified table: {joined}"
    );
}

/// [T-02 自己検証] 仮想生成列（GENERATED COLUMN）の追加も PRAGMA table_xinfo で確実に乖離検知すること
#[tokio::test]
async fn detect_generated_column_drift_via_table_xinfo() {
    let db: TestDb = TestDb::new().await;

    sqlx::query(
        "ALTER TABLE honey_bottles ADD COLUMN computed_serial INTEGER GENERATED ALWAYS AS (serial_number + 1) VIRTUAL",
    )
    .execute(&db.pool)
    .await
    .expect("add generated column");

    let errors: Vec<String> = verify_audit_triggers_match_schema(&db.pool)
        .await
        .expect_err("generated column drift MUST fail trigger verification via table_xinfo");

    let joined: String = errors.join("\n");
    assert!(
        joined.contains("computed_serial"),
        "error must flag generated column 'computed_serial': {joined}"
    );
}

/// [T-02 自己検証] 監査条件の反転（= 1）・末尾条件追加（OR 1）・UPDATE OF 列限定・対象外テーブルの別名監査トリガーを確実に検知すること
#[tokio::test]
async fn detect_inverted_replay_mode_update_of_and_excluded_table_audit_trigger() {
    let db: TestDb = TestDb::new().await;

    // 同一接続上で DDL（DROP TRIGGER -> CREATE TRIGGER）を連続実行し、
    // プール内別接続の古い SQLite スキーマキャッシュ（trigHash）参照を防ぐ。
    {
        let mut conn: PoolConnection<Sqlite> = db.pool.acquire().await.unwrap();

        // 1. 監査条件を = 1 に反転かつ UPDATE OF 列限定したトリガーへ差し替える。
        sqlx::query("DROP TRIGGER audit_flower_aliases_update")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TRIGGER audit_flower_aliases_update \
             AFTER UPDATE OF flower_id ON flower_aliases \
             FOR EACH ROW \
             WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 1 \
             BEGIN \
                 INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json) \
                 VALUES ('flower_aliases', 'UPDATE', json_object('id', NEW.id), \
                         json_object('id', OLD.id, 'flower_id', OLD.flower_id, 'alias', OLD.alias), \
                         json_object('id', NEW.id, 'flower_id', NEW.flower_id, 'alias', NEW.alias)); \
             END;",
        )
        .execute(&mut *conn)
        .await
        .unwrap();

        // 2. WHEN 条件の後ろに `OR 1` を追加したトリガーへ差し替える（部分一致では見逃される改ざん）。
        sqlx::query("DROP TRIGGER audit_flower_aliases_delete")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TRIGGER audit_flower_aliases_delete \
             AFTER DELETE ON flower_aliases \
             FOR EACH ROW \
             WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0 OR 1 \
             BEGIN \
                 INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json) \
                 VALUES ('flower_aliases', 'DELETE', json_object('id', OLD.id), \
                         json_object('id', OLD.id, 'flower_id', OLD.flower_id, 'alias', OLD.alias), \
                         NULL); \
             END;",
        )
        .execute(&mut *conn)
        .await
        .unwrap();

        // 3. 対象外テーブル（prefectures）に別名で tx_change_buffer へ書くトリガーを追加する。
        sqlx::raw_sql(
            "CREATE TRIGGER sneaky_pref_logger \
             AFTER UPDATE ON prefectures \
             FOR EACH ROW \
             BEGIN \
                 INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json) \
                 VALUES ('prefectures', 'UPDATE', json_object('id', NEW.id), NULL, NULL); \
             END;",
        )
        .execute(&mut *conn)
        .await
        .unwrap();
    }

    let errors: Vec<String> = verify_audit_triggers_match_schema(&db.pool)
        .await
        .expect_err("inverted condition, OR 1 suffix, UPDATE OF, and excluded audit trigger MUST all fail");

    let joined: String = errors.join("\n");
    assert!(
        errors
            .iter()
            .any(|err: &String| err.contains("audit_flower_aliases_update")
                && err.contains("UPDATE OF")),
        "must detect UPDATE OF column restriction on audit_flower_aliases_update: {joined}"
    );
    assert!(
        errors
            .iter()
            .any(|err: &String| err.contains("audit_flower_aliases_update")
                && err.contains("WHEN clause")
                && err.contains("replay_mode")
                && err.contains("= 1")),
        "must detect inverted replay_mode (= 1) condition on audit_flower_aliases_update: {joined}"
    );
    assert!(
        errors
            .iter()
            .any(|err: &String| err.contains("audit_flower_aliases_delete")
                && err.contains("WHEN clause")
                && err.contains("replay_mode")
                && err.contains("= 0 OR 1")),
        "must detect extra OR 1 appended to WHEN clause on audit_flower_aliases_delete: {joined}"
    );
    assert!(
        errors
            .iter()
            .any(|err: &String| err.contains("sneaky_pref_logger")
                && err.contains("prefectures")),
        "must detect arbitrarily named audit trigger on excluded table prefectures: {joined}"
    );
}

/// [T-02 動的検証] tx_runtime_context の制御行削除がガードで拒否され、仮に欠落してもフェイルセーフで監査記録が継続すること
#[tokio::test]
async fn verify_tx_runtime_context_row_deletion_is_blocked_and_audit_fails_safe() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-12T12:30:00.000+09:00";

    // 1. 通常運用では guard_tx_runtime_context_no_delete により制御行削除自体が拒否される。
    let del_err: sqlx::Error = sqlx::query("DELETE FROM tx_runtime_context WHERE id = 1")
        .execute(&db.pool)
        .await
        .expect_err("deleting tx_runtime_context control row must be blocked");
    assert!(del_err.to_string().contains("cannot be deleted"));

    // 2. 二重防御検証: 仮にガードを外して制御行が欠落しても、COALESCE(..., 0) = 0 により監査記録は継続する。
    sqlx::query("DROP TRIGGER guard_tx_runtime_context_no_delete")
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tx_runtime_context WHERE id = 1")
        .execute(&db.pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('failsafe_user', 'fs_e', 'fs_p', ?, ?)",
    )
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("insert user when context row missing");

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .expect("count buffer");
    assert_eq!(
        count, 1,
        "missing tx_runtime_context row must fail safe and keep recording audit changes"
    );
}

/// マイグレーション実行中の書込ロック競合（SQLITE_BUSY）で SQLite コード 5 と is_busy が保持されること
#[tokio::test]
async fn verify_migration_lock_contention_preserves_sqlite_busy_code() {
    let temp_dir: TempDir = TempDir::new().expect("temp dir");
    let db_path = temp_dir.path().join("migration_busy.db");

    // 接続 1 で BEGIN IMMEDIATE により書込ロックを保持する。
    let lock_cfg: V2SqliteConfig = V2SqliteConfig::new(&db_path)
        .with_max_connections(1)
        .with_busy_timeout(Duration::from_millis(50));
    let lock_pool: SqlitePool = connect_pool(&lock_cfg).await.expect("lock pool");
    let mut lock_conn = lock_pool.acquire().await.expect("acquire lock conn");
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *lock_conn)
        .await
        .expect("begin immediate lock");

    // 接続 2 でマイグレーション実行 -> SQLITE_BUSY (code=5, is_busy=true) が保持されること。
    let mig_cfg: V2SqliteConfig = V2SqliteConfig::new(&db_path)
        .with_max_connections(1)
        .with_busy_timeout(Duration::from_millis(50));
    let mig_pool: SqlitePool = connect_pool(&mig_cfg).await.expect("mig pool");
    let err: CoreError = apply_v2_migrations(&mig_pool)
        .await
        .expect_err("migration under active write lock must fail with SQLITE_BUSY");

    match err {
        CoreError::DbOperation(op) => {
            assert!(op.is_busy, "expected is_busy=true, got {op:?}");
            let code: SqliteErrorCode = op.sqlite_code.expect("SQLite code must be preserved");
            assert_eq!(code.primary_code, SqliteErrorCode::SQLITE_BUSY);
        }
        other => panic!("expected DbOperation(BUSY), got {other:?}"),
    }

    sqlx::query("ROLLBACK")
        .execute(&mut *lock_conn)
        .await
        .expect("release lock");
}

// =============================================================================
// 監査トリガーの動的捕捉・replay_mode 抑制テスト
// =============================================================================

/// [T-02 動的検証] 単一主キーテーブル（users）の INSERT/UPDATE/DELETE が全カラム JSON で tx_change_buffer へ捕捉されること
#[tokio::test]
async fn audit_triggers_capture_insert_update_delete_for_single_pk_table() {
    let db: TestDb = TestDb::new().await;
    let t0: &str = "2026-12-11T12:00:00.000+09:00";
    let t1: &str = "2026-12-11T12:05:00.000+09:00";

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, display_name, created_at, updated_at) \
         VALUES ('alice', 'e_hash', 'p_hash', NULL, ?, ?) RETURNING id",
    )
    .bind(t0)
    .bind(t0)
    .fetch_one(&db.pool)
    .await
    .expect("insert user");

    sqlx::query("UPDATE users SET display_name = 'Alice', updated_at = ? WHERE id = ?")
        .bind(t1)
        .bind(user_id)
        .execute(&db.pool)
        .await
        .expect("update user");

    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(user_id)
        .execute(&db.pool)
        .await
        .expect("delete user");

    let rows: Vec<SqliteRow> = sqlx::query(
        "SELECT seq, table_name, op, record_key_json, before_json, after_json \
         FROM tx_change_buffer ORDER BY seq ASC",
    )
    .fetch_all(&db.pool)
    .await
    .expect("read tx_change_buffer");

    assert_eq!(rows.len(), 3);

    let expected_columns: BTreeSet<String> = fetch_table_columns(&db.pool, "users").await;

    // 1. INSERT
    let ins_table: String = rows[0].get("table_name");
    let ins_op: String = rows[0].get("op");
    let ins_key_raw: String = rows[0].get("record_key_json");
    let ins_before_raw: Option<String> = rows[0].get("before_json");
    let ins_after_raw: String = rows[0]
        .get::<Option<String>, _>("after_json")
        .expect("INSERT after_json must exist");
    assert_eq!(ins_table, "users");
    assert_eq!(ins_op, "INSERT");
    let ins_key: Value = serde_json::from_str(&ins_key_raw).expect("parse insert key");
    assert_eq!(ins_key, serde_json::json!({ "id": user_id }));
    assert!(ins_before_raw.is_none());
    let ins_after: Value = serde_json::from_str(&ins_after_raw).expect("parse insert after");
    assert_json_object_keys_equal(&ins_after, &expected_columns);
    assert_eq!(ins_after["display_name"], Value::Null);
    assert_eq!(ins_after["terminated_at"], Value::Null);
    assert_eq!(ins_after["id"], serde_json::json!(user_id));

    // 2. UPDATE
    let upd_op: String = rows[1].get("op");
    let upd_before_raw: String = rows[1]
        .get::<Option<String>, _>("before_json")
        .expect("UPDATE before_json must exist");
    let upd_after_raw: String = rows[1]
        .get::<Option<String>, _>("after_json")
        .expect("UPDATE after_json must exist");
    assert_eq!(upd_op, "UPDATE");
    let upd_before: Value = serde_json::from_str(&upd_before_raw).expect("parse update before");
    let upd_after: Value = serde_json::from_str(&upd_after_raw).expect("parse update after");
    assert_json_object_keys_equal(&upd_before, &expected_columns);
    assert_json_object_keys_equal(&upd_after, &expected_columns);
    assert_eq!(upd_before["display_name"], Value::Null);
    assert_eq!(upd_after["display_name"], serde_json::json!("Alice"));
    assert_eq!(upd_after["updated_at"], serde_json::json!(t1));

    // 3. DELETE
    let del_op: String = rows[2].get("op");
    let del_before_raw: String = rows[2]
        .get::<Option<String>, _>("before_json")
        .expect("DELETE before_json must exist");
    let del_after_raw: Option<String> = rows[2].get("after_json");
    assert_eq!(del_op, "DELETE");
    let del_before: Value = serde_json::from_str(&del_before_raw).expect("parse delete before");
    assert_json_object_keys_equal(&del_before, &expected_columns);
    assert_eq!(del_before["display_name"], serde_json::json!("Alice"));
    assert!(del_after_raw.is_none());
}

/// [T-02 動的検証] 複合主キーテーブル（honey_bottle_flowers）の INSERT/DELETE が複合 record_key_json で捕捉されること
#[tokio::test]
async fn audit_triggers_capture_composite_primary_key_table() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-11T12:00:00.000+09:00";

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('comp_user', 'comp_e', 'comp_p', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert user");

    let flower_id: i64 = sqlx::query_scalar(
        "INSERT INTO flowers (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'アカシア', ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert flower");

    let product_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'アカシア百花', ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert product");

    let variant_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert variant");

    let bottle_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_bottles (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_id)
    .bind(variant_id)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert bottle");

    // セットアップ分のバッファを消去し、honey_bottle_flowers の変更のみを検証する。
    sqlx::query("DELETE FROM tx_change_buffer")
        .execute(&db.pool)
        .await
        .expect("clear buffer");

    sqlx::query("INSERT INTO honey_bottle_flowers (honey_bottle_id, flower_id) VALUES (?, ?)")
        .bind(bottle_id)
        .bind(flower_id)
        .execute(&db.pool)
        .await
        .expect("insert honey_bottle_flowers");

    sqlx::query("DELETE FROM honey_bottle_flowers WHERE honey_bottle_id = ? AND flower_id = ?")
        .bind(bottle_id)
        .bind(flower_id)
        .execute(&db.pool)
        .await
        .expect("delete honey_bottle_flowers");

    let rows: Vec<SqliteRow> = sqlx::query(
        "SELECT table_name, op, record_key_json, before_json, after_json \
         FROM tx_change_buffer ORDER BY seq ASC",
    )
    .fetch_all(&db.pool)
    .await
    .expect("read buffer");

    assert_eq!(rows.len(), 2);

    let ins_table: String = rows[0].get("table_name");
    let ins_op: String = rows[0].get("op");
    let ins_key_raw: String = rows[0].get("record_key_json");
    let ins_after_raw: String = rows[0]
        .get::<Option<String>, _>("after_json")
        .expect("INSERT after_json must exist");
    assert_eq!(ins_table, "honey_bottle_flowers");
    assert_eq!(ins_op, "INSERT");
    let key: Value = serde_json::from_str(&ins_key_raw).expect("parse composite key");
    assert_eq!(
        key,
        serde_json::json!({ "honey_bottle_id": bottle_id, "flower_id": flower_id })
    );
    let after: Value = serde_json::from_str(&ins_after_raw).expect("parse composite after");
    assert_eq!(after, key);

    let del_op: String = rows[1].get("op");
    let del_before_raw: String = rows[1]
        .get::<Option<String>, _>("before_json")
        .expect("DELETE before_json must exist");
    let del_after_raw: Option<String> = rows[1].get("after_json");
    assert_eq!(del_op, "DELETE");
    let del_before: Value = serde_json::from_str(&del_before_raw).expect("parse composite before");
    assert_eq!(del_before, key);
    assert!(del_after_raw.is_none());
}

/// [T-02 動的検証] tx_runtime_context.replay_mode = 1 の間は監査トリガーが発火せず tx_change_buffer に記録されないこと
#[tokio::test]
async fn audit_triggers_are_suppressed_when_replay_mode_is_enabled() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-11T12:00:00.000+09:00";

    sqlx::query("UPDATE tx_runtime_context SET replay_mode = 1 WHERE id = 1")
        .execute(&db.pool)
        .await
        .expect("enable replay_mode");

    sqlx::query(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('replayed_user', 'rep_e', 'rep_p', ?, ?)",
    )
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("insert user under replay_mode");

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tx_change_buffer")
        .fetch_one(&db.pool)
        .await
        .expect("count buffer");
    assert_eq!(
        count, 0,
        "audit triggers must not capture writes while replay_mode = 1"
    );
}

// =============================================================================
// スキーマ ⇔ 監査トリガー構造照合エンジン
// =============================================================================

async fn verify_audit_triggers_match_schema(pool: &SqlitePool) -> Result<(), Vec<String>> {
    let mut errors: Vec<String> = Vec::new();

    let audited_set: BTreeSet<&str> = AUDITED_TABLES.iter().copied().collect();
    let excluded_set: BTreeSet<&str> = EXCLUDED_TABLES.iter().copied().collect();

    // 1. sqlite_master 上のすべてのユーザーテーブルがいずれかに明示分類されていることを検証する。
    let actual_tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master \
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' \
         ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .expect("query tables");

    let actual_set: BTreeSet<&str> = actual_tables.iter().map(String::as_str).collect();

    for table in &actual_set {
        if !audited_set.contains(table) && !excluded_set.contains(table) {
            errors.push(format!(
                "unclassified table '{table}': add to AUDITED_TABLES (with triggers) or EXCLUDED_TABLES"
            ));
        }
    }
    for expected in audited_set.union(&excluded_set) {
        if !actual_set.contains(expected) {
            errors.push(format!("expected table '{expected}' does not exist in DB"));
        }
    }

    // 2. sqlite_master から全トリガー定義を読み込む。
    let trigger_rows: Vec<SqliteRow> =
        sqlx::query("SELECT name, tbl_name, sql FROM sqlite_master WHERE type = 'trigger'")
            .fetch_all(pool)
            .await
            .expect("query triggers");

    let mut triggers_by_name: HashMap<String, (String, String)> = HashMap::new();
    for row in trigger_rows {
        let name: String = row.get("name");
        let tbl_name: String = row.get("tbl_name");
        let sql: String = row.get("sql");
        triggers_by_name.insert(name, (tbl_name, sql));
    }

    // 3. 対象外テーブルに tx_change_buffer へ書き込むトリガーが（名前を問わず）付いていないことを検証する。
    for (trig_name, (tbl_name, sql)) in &triggers_by_name {
        if excluded_set.contains(tbl_name.as_str())
            && sql.to_ascii_lowercase().contains("tx_change_buffer")
        {
            errors.push(format!(
                "excluded table '{tbl_name}' unexpectedly has audit trigger '{trig_name}' writing to tx_change_buffer"
            ));
        }
    }

    // 4. 各監査対象テーブルの PRAGMA table_info（全カラム・PK）と 3 トリガーを突き合わせる。
    for table in &audited_set {
        if !actual_set.contains(table) {
            continue;
        }
        let (all_columns, pk_columns): (BTreeSet<String>, BTreeSet<String>) =
            fetch_table_columns_and_pks(pool, table).await;

        verify_single_trigger(
            &triggers_by_name,
            table,
            "insert",
            &all_columns,
            &pk_columns,
            &mut errors,
        );
        verify_single_trigger(
            &triggers_by_name,
            table,
            "update",
            &all_columns,
            &pk_columns,
            &mut errors,
        );
        verify_single_trigger(
            &triggers_by_name,
            table,
            "delete",
            &all_columns,
            &pk_columns,
            &mut errors,
        );
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn verify_single_trigger(
    triggers: &HashMap<String, (String, String)>,
    table: &str,
    op: &str,
    expected_columns: &BTreeSet<String>,
    pk_columns: &BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let trig_name: String = format!("audit_{table}_{op}");
    let Some((tbl_name, sql)) = triggers.get(&trig_name) else {
        errors.push(format!("missing trigger '{trig_name}' on table '{table}'"));
        return;
    };

    if tbl_name != table {
        errors.push(format!(
            "trigger '{trig_name}' targets '{tbl_name}' instead of '{table}'"
        ));
    }

    let normalized_sql: String = normalize_whitespace(sql);
    let upper_sql: String = normalized_sql.to_ascii_uppercase();

    // 発火イベント種別および UPDATE OF による列限定がないことを検証する。
    let expected_event_header: String = match op {
        "insert" => format!("AFTER INSERT ON {}", table.to_ascii_uppercase()),
        "update" => format!("AFTER UPDATE ON {}", table.to_ascii_uppercase()),
        "delete" => format!("AFTER DELETE ON {}", table.to_ascii_uppercase()),
        _ => unreachable!(),
    };
    if !upper_sql.contains(&expected_event_header) {
        errors.push(format!(
            "trigger '{trig_name}' does not match expected event header '{expected_event_header}'"
        ));
    }
    if op == "update" && upper_sql.contains("AFTER UPDATE OF ") {
        errors.push(format!(
            "trigger '{trig_name}' must not restrict columns with UPDATE OF"
        ));
    }

    // 監査条件式全体（FOR EACH ROW WHEN <expr> BEGIN）を切り出して完全一致で照合する。
    // 部分一致だと `= 0 OR 1` のような条件追加を見逃すため、式全体を比較する。
    let expected_when_expr: &str =
        "COALESCE((SELECT REPLAY_MODE FROM TX_RUNTIME_CONTEXT WHERE ID = 1), 0) = 0";
    let actual_when_expr: Option<&str> = upper_sql
        .split_once("FOR EACH ROW WHEN ")
        .and_then(|(_, after_when)| after_when.split_once(" BEGIN "))
        .map(|(expr, _)| expr.trim());
    if actual_when_expr != Some(expected_when_expr) {
        errors.push(format!(
            "trigger '{trig_name}' WHEN clause '{actual_when_expr:?}' does not exactly match required replay_mode audit guard '{expected_when_expr}'"
        ));
    }

    let json_objects: Vec<Vec<(String, String)>> = extract_json_object_pairs(sql);

    match op {
        "insert" => {
            if json_objects.len() != 2 {
                errors.push(format!(
                    "trigger '{trig_name}' expected 2 json_object() calls (record_key, after), found {}",
                    json_objects.len()
                ));
                return;
            }
            check_json_object_mapping(
                &trig_name,
                "record_key_json",
                &json_objects[0],
                pk_columns,
                "NEW",
                errors,
            );
            check_json_object_mapping(
                &trig_name,
                "after_json",
                &json_objects[1],
                expected_columns,
                "NEW",
                errors,
            );
        }
        "update" => {
            if json_objects.len() != 3 {
                errors.push(format!(
                    "trigger '{trig_name}' expected 3 json_object() calls (record_key, before, after), found {}",
                    json_objects.len()
                ));
                return;
            }
            check_json_object_mapping(
                &trig_name,
                "record_key_json",
                &json_objects[0],
                pk_columns,
                "NEW",
                errors,
            );
            check_json_object_mapping(
                &trig_name,
                "before_json",
                &json_objects[1],
                expected_columns,
                "OLD",
                errors,
            );
            check_json_object_mapping(
                &trig_name,
                "after_json",
                &json_objects[2],
                expected_columns,
                "NEW",
                errors,
            );
        }
        "delete" => {
            if json_objects.len() != 2 {
                errors.push(format!(
                    "trigger '{trig_name}' expected 2 json_object() calls (record_key, before), found {}",
                    json_objects.len()
                ));
                return;
            }
            check_json_object_mapping(
                &trig_name,
                "record_key_json",
                &json_objects[0],
                pk_columns,
                "OLD",
                errors,
            );
            check_json_object_mapping(
                &trig_name,
                "before_json",
                &json_objects[1],
                expected_columns,
                "OLD",
                errors,
            );
        }
        _ => unreachable!(),
    }
}

fn check_json_object_mapping(
    trig_name: &str,
    slot_name: &str,
    pairs: &[(String, String)],
    expected_cols: &BTreeSet<String>,
    expected_prefix: &str,
    errors: &mut Vec<String>,
) {
    let mut actual_cols: BTreeSet<String> = BTreeSet::new();
    for (key, expr) in pairs {
        if !actual_cols.insert(key.clone()) {
            errors.push(format!(
                "trigger '{trig_name}' ({slot_name}) has duplicate JSON key '{key}'"
            ));
        }
        let expected_expr: String = format!("{expected_prefix}.{key}");
        if expr != &expected_expr {
            errors.push(format!(
                "trigger '{trig_name}' ({slot_name}) key '{key}' maps to '{expr}', expected '{expected_expr}'"
            ));
        }
    }

    for missing in expected_cols.difference(&actual_cols) {
        errors.push(format!(
            "trigger '{trig_name}' ({slot_name}) is missing column '{missing}'"
        ));
    }
    for extra in actual_cols.difference(expected_cols) {
        errors.push(format!(
            "trigger '{trig_name}' ({slot_name}) references unknown column '{extra}'"
        ));
    }
}

/// トリガー SQL 内の全 `json_object('k1', PREFIX.c1, ...)` 呼び出しを `(key, expr)` ペア列へ抽出する。
fn extract_json_object_pairs(sql: &str) -> Vec<Vec<(String, String)>> {
    let mut results: Vec<Vec<(String, String)>> = Vec::new();
    let needle: &str = "json_object(";
    let mut search_from: usize = 0;

    while let Some(rel_idx) = sql[search_from..].find(needle) {
        let start: usize = search_from + rel_idx + needle.len();
        let Some(end_rel) = sql[start..].find(')') else {
            break;
        };
        let inside: &str = &sql[start..start + end_rel];
        let tokens: Vec<String> = inside
            .split(',')
            .map(|part: &str| part.trim().to_string())
            .filter(|part: &String| !part.is_empty())
            .collect();

        let mut pairs: Vec<(String, String)> = Vec::new();
        for chunk in tokens.chunks(2) {
            if chunk.len() == 2 {
                let key: String = chunk[0].trim_matches('\'').to_string();
                let expr: String = chunk[1].clone();
                pairs.push((key, expr));
            }
        }
        results.push(pairs);
        search_from = start + end_rel + 1;
    }

    results
}

async fn fetch_table_columns(pool: &SqlitePool, table: &str) -> BTreeSet<String> {
    let (all_columns, _pk_columns): (BTreeSet<String>, BTreeSet<String>) =
        fetch_table_columns_and_pks(pool, table).await;
    all_columns
}

async fn fetch_table_columns_and_pks(
    pool: &SqlitePool,
    table: &str,
) -> (BTreeSet<String>, BTreeSet<String>) {
    // PRAGMA table_xinfo は通常列に加えて生成列（VIRTUAL/STORED）も返すため、生成列の監査漏れも検知できる。
    let query: String = format!("PRAGMA table_xinfo(\"{table}\")");
    let rows: Vec<SqliteRow> = sqlx::query(&query)
        .fetch_all(pool)
        .await
        .expect("pragma table_xinfo");

    let mut all_columns: BTreeSet<String> = BTreeSet::new();
    let mut pk_columns: BTreeSet<String> = BTreeSet::new();

    for row in rows {
        let name: String = row.get("name");
        let pk: i64 = row.get("pk");
        all_columns.insert(name.clone());
        if pk > 0 {
            pk_columns.insert(name);
        }
    }

    (all_columns, pk_columns)
}

fn normalize_whitespace(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<&str>>().join(" ")
}

fn assert_json_object_keys_equal(value: &Value, expected_columns: &BTreeSet<String>) {
    let obj: &Map<String, Value> = value
        .as_object()
        .expect("audit buffer row image must be a JSON object");
    let actual: BTreeSet<String> = obj.keys().cloned().collect();
    assert_eq!(&actual, expected_columns);
}
