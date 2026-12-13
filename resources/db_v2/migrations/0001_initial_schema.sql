-- HoneyNote v2 初期スキーマ定義（SQLite STRICT）
--
-- 全体不変条件（Global invariants）:
-- 1. 全テーブルに SQLite STRICT モードを適用する。
-- 2. 日時カラム（*_at）はアプリ側 Clock から明示供給する JST（+09:00）ミリ秒 RFC3339 文字列
--    （YYYY-MM-DDTHH:MM:SS.sss+09:00）を格納する。SQLite の CURRENT_TIMESTAMP（UTC）や
--    自動更新トリガーは一切使用しない。
-- 3. 日付のみカラム（purchased_on）は YYYY-MM-DD 形式の TEXT とし、時刻を付与しない。
-- 4. 未知・未設定の値は原則 NULL で保存し、0 や空文字へ暗黙変換しない。
-- 5. ON DELETE CASCADE / ON DELETE SET NULL は使用せず、すべての関連変更をアプリ側
--    Transaction 内で明示実行することで、監査トリガーの捕捉漏れを構造的に防ぐ。

-- =============================================================================
-- 1. 認証・共通マスター系（Authentication & Shared Master Tables）
-- =============================================================================

-- ユーザー情報。terminated_at が非 NULL の場合は退会・失効済み（Expired）として拒否する。
CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE CHECK (length(username) >= 1),
    email_hash TEXT NOT NULL UNIQUE CHECK (length(email_hash) >= 1),
    password_hash TEXT NOT NULL CHECK (length(password_hash) >= 1),
    display_name TEXT NULL CHECK (display_name IS NULL OR length(display_name) BETWEEN 1 AND 50),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    terminated_at TEXT NULL
) STRICT;

-- 全ユーザー共通の都道府県マスター（読取専用）。
-- 上限件数をスキーマ側でハードコードせず id >= 1 のみ保証する。
-- データ投入はマイグレーション SQL ではなく専用バッチ（および復旧スクリプト）で冪等に実行するため、
-- 監査トリガーの対象外とする。
CREATE TABLE prefectures (
    id INTEGER PRIMARY KEY CHECK (id >= 1),
    name_jp TEXT NOT NULL CHECK (length(name_jp) >= 1),
    name_en TEXT NOT NULL CHECK (length(name_en) >= 1)
) STRICT;

-- ユーザー所有の養蜂家マスター。
CREATE TABLE beekeepers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    name_jp TEXT NOT NULL CHECK (length(name_jp) BETWEEN 1 AND 1024),
    name_en TEXT NULL CHECK (name_en IS NULL OR length(name_en) BETWEEN 1 AND 1024),
    founding_year INTEGER NULL CHECK (founding_year BETWEEN 1 AND 9999),
    location_prefecture_id INTEGER NULL REFERENCES prefectures(id),
    location_city TEXT NULL,
    website_url TEXT NULL,
    note TEXT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (owner_user_id, name_jp)
) STRICT;

-- ユーザー所有の蜜源花マスター。
CREATE TABLE flowers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    name_jp TEXT NOT NULL CHECK (length(name_jp) BETWEEN 1 AND 1024),
    name_en TEXT NULL CHECK (name_en IS NULL OR length(name_en) BETWEEN 1 AND 1024),
    scientific_name TEXT NULL,
    short_note TEXT NULL,
    flower_type TEXT NULL,
    image_path TEXT NULL,
    note TEXT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

-- 花の別名（N:1）。
CREATE TABLE flower_aliases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    flower_id INTEGER NOT NULL REFERENCES flowers(id),
    alias TEXT NOT NULL CHECK (length(alias) >= 1)
) STRICT;

-- 花の色（N:1）。
CREATE TABLE flower_colors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    flower_id INTEGER NOT NULL REFERENCES flowers(id),
    color TEXT NOT NULL CHECK (length(color) >= 1)
) STRICT;

-- 花の原産地域・分布（N:1）。
CREATE TABLE flower_origin_regions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    flower_id INTEGER NOT NULL REFERENCES flowers(id),
    region TEXT NOT NULL CHECK (length(region) >= 1)
) STRICT;

-- 花の開花月（N:1、1〜12 月）。
CREATE TABLE flower_bloom_months (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    flower_id INTEGER NOT NULL REFERENCES flowers(id),
    month INTEGER NOT NULL CHECK (month BETWEEN 1 AND 12)
) STRICT;

-- =============================================================================
-- 2. 2 階層商品マスター系（Product -> Variant）
-- =============================================================================

-- 販売カタログの共通商品マスター（ユーザー所有）。
CREATE TABLE honey_products (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    name_jp TEXT NOT NULL CHECK (length(name_jp) BETWEEN 1 AND 1024),
    name_en TEXT NULL CHECK (name_en IS NULL OR length(name_en) BETWEEN 1 AND 1024),
    beekeeper_id INTEGER NULL REFERENCES beekeepers(id),
    honey_type TEXT NULL,
    origin_country TEXT NULL,
    origin_region TEXT NULL,
    origin_city TEXT NULL,
    note TEXT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (id, owner_user_id)
) STRICT;

-- カタログ商品と蜜源花の多対多関連。
CREATE TABLE honey_product_flowers (
    product_id INTEGER NOT NULL REFERENCES honey_products(id),
    flower_id INTEGER NOT NULL REFERENCES flowers(id),
    PRIMARY KEY (product_id, flower_id)
) STRICT;

-- 販売バリエーション（採蜜年・内容量 g・ラベル等）。
-- volume_grams は PositiveGrams（NonZeroU32）範囲: 1..=4,294,967,295 g。
CREATE TABLE honey_product_variants (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    product_id INTEGER NOT NULL REFERENCES honey_products(id),
    variant_label TEXT NULL CHECK (variant_label IS NULL OR length(variant_label) BETWEEN 1 AND 256),
    harvest_year INTEGER NULL CHECK (harvest_year BETWEEN 1 AND 9999),
    volume_grams INTEGER NULL CHECK (volume_grams BETWEEN 1 AND 4294967295),
    note TEXT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (id, product_id, owner_user_id),
    FOREIGN KEY (product_id, owner_user_id) REFERENCES honey_products(id, owner_user_id)
) STRICT;

-- =============================================================================
-- 3. 物理ボトル・スナップショット・観察・メモ系
-- =============================================================================

-- ユーザー所有の物理的な蜂蜜ボトル 1 本。
-- serial_number: ユーザー内不変・重複なし・再利用なし連番。
-- user_management_number: 任意の手動管理番号（ユーザー内一意、複数 NULL 許容）。
-- archived_at: NULL = Active、非 NULL = Archived。
CREATE TABLE honey_bottles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    product_id INTEGER NOT NULL REFERENCES honey_products(id),
    variant_id INTEGER NOT NULL REFERENCES honey_product_variants(id),
    serial_number INTEGER NOT NULL CHECK (serial_number >= 1),
    user_management_number TEXT NULL CHECK (
        user_management_number IS NULL OR length(user_management_number) BETWEEN 1 AND 256
    ),
    purchased_on TEXT NULL CHECK (purchased_on IS NULL OR length(purchased_on) = 10),
    purchase_place TEXT NULL CHECK (
        purchase_place IS NULL OR length(purchase_place) BETWEEN 1 AND 2048
    ),
    archived_at TEXT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (owner_user_id, serial_number),
    UNIQUE (owner_user_id, user_management_number),
    FOREIGN KEY (variant_id, product_id, owner_user_id)
        REFERENCES honey_product_variants(id, product_id, owner_user_id)
) STRICT;

-- ボトルと 1:1 の商品・バリエーション値スナップショット。
-- 作成後のマスター編集には自動追従せず、ボトル単位で独立編集できる。
CREATE TABLE honey_bottle_product_snapshots (
    honey_bottle_id INTEGER PRIMARY KEY REFERENCES honey_bottles(id),
    name_jp TEXT NOT NULL CHECK (length(name_jp) BETWEEN 1 AND 1024),
    name_en TEXT NULL CHECK (name_en IS NULL OR length(name_en) BETWEEN 1 AND 1024),
    beekeeper_name_jp TEXT NULL CHECK (
        beekeeper_name_jp IS NULL OR length(beekeeper_name_jp) BETWEEN 1 AND 1024
    ),
    beekeeper_name_en TEXT NULL CHECK (
        beekeeper_name_en IS NULL OR length(beekeeper_name_en) BETWEEN 1 AND 1024
    ),
    honey_type TEXT NULL,
    origin_country TEXT NULL,
    origin_region TEXT NULL,
    origin_city TEXT NULL,
    variant_label TEXT NULL CHECK (variant_label IS NULL OR length(variant_label) BETWEEN 1 AND 256),
    harvest_year INTEGER NULL CHECK (harvest_year BETWEEN 1 AND 9999),
    volume_grams INTEGER NULL CHECK (volume_grams BETWEEN 1 AND 4294967295),
    product_note TEXT NULL,
    variant_note TEXT NULL,
    updated_at TEXT NOT NULL
) STRICT;

-- ボトル単位の蜜源花関連（作成時に Product の花構成を複製し、以後ボトル単位で独立編集可能）。
CREATE TABLE honey_bottle_flowers (
    honey_bottle_id INTEGER NOT NULL REFERENCES honey_bottles(id),
    flower_id INTEGER NOT NULL REFERENCES flowers(id),
    PRIMARY KEY (honey_bottle_id, flower_id)
) STRICT;

-- 追記型の観察履歴（honey_bottles とは別の Aggregate Root）。
-- すべての観察属性および memo が NULL となる空観察を CHECK 制約で禁止する。
CREATE TABLE honey_observations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    honey_bottle_id INTEGER NOT NULL REFERENCES honey_bottles(id),
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    observed_at TEXT NOT NULL,
    color_category TEXT NULL,
    color_hex TEXT NULL,
    color_note TEXT NULL,
    aroma_intensity TEXT NULL,
    aroma_type TEXT NULL,
    aroma_note TEXT NULL,
    sweetness_intensity TEXT NULL,
    acidity TEXT NULL,
    mouthfeel TEXT NULL,
    finish TEXT NULL,
    taste_note TEXT NULL,
    crystallization_level TEXT NULL,
    crystal_texture TEXT NULL,
    preference INTEGER NULL CHECK (preference BETWEEN 1 AND 5),
    usage TEXT NULL,
    tags TEXT NULL,
    memo TEXT NULL,
    created_at TEXT NOT NULL,
    CHECK (
        color_category IS NOT NULL
        OR color_hex IS NOT NULL
        OR color_note IS NOT NULL
        OR aroma_intensity IS NOT NULL
        OR aroma_type IS NOT NULL
        OR aroma_note IS NOT NULL
        OR sweetness_intensity IS NOT NULL
        OR acidity IS NOT NULL
        OR mouthfeel IS NOT NULL
        OR finish IS NOT NULL
        OR taste_note IS NOT NULL
        OR crystallization_level IS NOT NULL
        OR crystal_texture IS NOT NULL
        OR preference IS NOT NULL
        OR usage IS NOT NULL
        OR tags IS NOT NULL
        OR memo IS NOT NULL
    )
) STRICT;

-- ボトル用メモ（別 Entity、先行定義）。
CREATE TABLE honey_bottle_memos (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    honey_bottle_id INTEGER NOT NULL REFERENCES honey_bottles(id),
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    body TEXT NOT NULL CHECK (length(body) >= 1),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

-- =============================================================================
-- 4. 連番・論理クロック（CommitSeq）・冪等性・監査トリガー基盤系
-- =============================================================================

-- ユーザー内ボトル連番の高水位（減少しない・削除後も再利用しない）。
CREATE TABLE user_bottle_sequences (
    user_id INTEGER PRIMARY KEY REFERENCES users(id),
    last_serial INTEGER NOT NULL CHECK (last_serial >= 0),
    updated_at TEXT NOT NULL
) STRICT;

-- HoneyNote 全体で単一の論理クロック（commit_seq）および書き込みトランザクション確定記録。
-- 書き込み Transaction 1 件につき CommitSeq を 1 つ採番する。
CREATE TABLE db_transactions (
    commit_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    transaction_id TEXT NOT NULL UNIQUE,
    operation_id TEXT NOT NULL,
    operation_name TEXT NOT NULL,
    actor_user_id INTEGER NULL REFERENCES users(id),
    created_at TEXT NOT NULL
) STRICT;

-- 成功済みの冪等性キー記録（作成時の CommitSeq と同一トランザクションで確定する）。
CREATE TABLE idempotency_keys (
    owner_user_id INTEGER NOT NULL REFERENCES users(id),
    request_id TEXT NOT NULL,
    operation_name TEXT NOT NULL,
    fingerprint_version INTEGER NOT NULL CHECK (fingerprint_version >= 1),
    command_fingerprint TEXT NOT NULL,
    response_json TEXT NOT NULL,
    commit_seq INTEGER NOT NULL REFERENCES db_transactions(commit_seq),
    created_at TEXT NOT NULL,
    PRIMARY KEY (owner_user_id, request_id)
) STRICT;

-- 監査トリガー制御用の単一行ランタイムコンテキスト（監査トリガー対象外）。
-- replay_mode = 0: 通常運用（監査トリガーが tx_change_buffer へ変更を記録する）。
-- replay_mode = 1: 復旧リプレイ中（監査トリガーの発火を抑制する）。
CREATE TABLE tx_runtime_context (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    active_transaction_id TEXT NULL,
    active_commit_seq INTEGER NULL,
    replay_mode INTEGER NOT NULL CHECK (replay_mode IN (0, 1))
) STRICT;

INSERT INTO tx_runtime_context (id, active_transaction_id, active_commit_seq, replay_mode)
VALUES (1, NULL, NULL, 0);

-- 監査トリガーがトランザクション内の行変更を一次蓄積するバッファ（監査トリガー対象外）。
CREATE TABLE tx_change_buffer (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    table_name TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('INSERT', 'UPDATE', 'DELETE')),
    record_key_json TEXT NOT NULL,
    before_json TEXT NULL,
    after_json TEXT NULL
) STRICT;

-- 復旧・検証先 DB において適用済みリカバリトランザクションを記録するテーブル（監査トリガー対象外）。
CREATE TABLE applied_recovery_transactions (
    transaction_id TEXT PRIMARY KEY,
    commit_seq INTEGER NOT NULL,
    normalized_hash TEXT NOT NULL,
    applied_at TEXT NOT NULL
) STRICT;

-- =============================================================================
-- 5. 標準インデックス（外部キー参照・所有者検索用）
-- =============================================================================

CREATE INDEX idx_beekeepers_owner_user_id ON beekeepers(owner_user_id);
CREATE INDEX idx_beekeepers_location_prefecture_id ON beekeepers(location_prefecture_id);

CREATE INDEX idx_flowers_owner_user_id ON flowers(owner_user_id);
CREATE INDEX idx_flower_aliases_flower_id ON flower_aliases(flower_id);
CREATE INDEX idx_flower_colors_flower_id ON flower_colors(flower_id);
CREATE INDEX idx_flower_origin_regions_flower_id ON flower_origin_regions(flower_id);
CREATE INDEX idx_flower_bloom_months_flower_id ON flower_bloom_months(flower_id);

CREATE INDEX idx_honey_products_owner_user_id ON honey_products(owner_user_id);
CREATE INDEX idx_honey_products_beekeeper_id ON honey_products(beekeeper_id);
CREATE INDEX idx_honey_product_flowers_flower_id ON honey_product_flowers(flower_id);

CREATE INDEX idx_honey_product_variants_owner_user_id ON honey_product_variants(owner_user_id);
CREATE INDEX idx_honey_product_variants_product_id ON honey_product_variants(product_id);

CREATE INDEX idx_honey_bottles_owner_user_id ON honey_bottles(owner_user_id);
CREATE INDEX idx_honey_bottles_product_id ON honey_bottles(product_id);
CREATE INDEX idx_honey_bottles_variant_id ON honey_bottles(variant_id);
CREATE INDEX idx_honey_bottle_flowers_flower_id ON honey_bottle_flowers(flower_id);

CREATE INDEX idx_honey_observations_honey_bottle_id ON honey_observations(honey_bottle_id);
CREATE INDEX idx_honey_observations_owner_user_id ON honey_observations(owner_user_id);

CREATE INDEX idx_honey_bottle_memos_honey_bottle_id ON honey_bottle_memos(honey_bottle_id);
CREATE INDEX idx_honey_bottle_memos_owner_user_id ON honey_bottle_memos(owner_user_id);

CREATE INDEX idx_idempotency_keys_commit_seq ON idempotency_keys(commit_seq);
CREATE INDEX idx_db_transactions_actor_user_id ON db_transactions(actor_user_id);

-- =============================================================================
-- 6. データ不変条件・制御行保護ガードトリガー（監査バッファには書き込まない）
-- =============================================================================

-- 監査制御行（id = 1）の誤削除を防ぎ、無記録書き込みを構造的に遮断する。
CREATE TRIGGER guard_tx_runtime_context_no_delete
BEFORE DELETE ON tx_runtime_context
FOR EACH ROW
BEGIN
    SELECT RAISE(ABORT, 'tx_runtime_context control row cannot be deleted');
END;

-- 物理ボトルの不変項目（serial_number / owner_user_id / created_at）の変更を拒否する。
CREATE TRIGGER guard_honey_bottles_immutable_fields
BEFORE UPDATE ON honey_bottles
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
     AND (
         NEW.serial_number <> OLD.serial_number
         OR NEW.owner_user_id <> OLD.owner_user_id
         OR NEW.created_at <> OLD.created_at
     )
BEGIN
    SELECT RAISE(ABORT, 'honey_bottles immutable fields (serial_number, owner_user_id, created_at) cannot be modified');
END;

-- 既発行の高水位以下の連番を再利用してボトル登録することを拒否する。
-- （通常採番では BEGIN IMMEDIATE 内で新ボトル挿入後に user_bottle_sequences.last_serial を更新する）
CREATE TRIGGER guard_honey_bottles_no_serial_reuse
BEFORE INSERT ON honey_bottles
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
     AND NEW.serial_number <= COALESCE(
         (SELECT last_serial FROM user_bottle_sequences WHERE user_id = NEW.owner_user_id),
         0
     )
BEGIN
    SELECT RAISE(ABORT, 'honey_bottles.serial_number must exceed user_bottle_sequences.last_serial');
END;

-- ユーザー内連番高水位（last_serial）の減少を拒否する。
CREATE TRIGGER guard_user_bottle_sequences_no_decrease
BEFORE UPDATE ON user_bottle_sequences
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
     AND NEW.last_serial < OLD.last_serial
BEGIN
    SELECT RAISE(ABORT, 'user_bottle_sequences.last_serial cannot decrease');
END;

-- ユーザー内連番高水位行の所有者（user_id）変更による高水位リセットを拒否する。
CREATE TRIGGER guard_user_bottle_sequences_immutable_user
BEFORE UPDATE ON user_bottle_sequences
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
     AND NEW.user_id <> OLD.user_id
BEGIN
    SELECT RAISE(ABORT, 'user_bottle_sequences.user_id cannot be modified');
END;

-- ユーザー内連番高水位行の削除を拒否する。
CREATE TRIGGER guard_user_bottle_sequences_no_delete
BEFORE DELETE ON user_bottle_sequences
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    SELECT RAISE(ABORT, 'user_bottle_sequences high-water mark row cannot be deleted');
END;
