-- HoneyNote v2 行単位監査トリガー定義（方式 2 / Approach 2）
--
-- tx_runtime_context.replay_mode = 0 の通常運用時、対象 18 業務テーブルに対するすべての
-- INSERT / UPDATE / DELETE について変更前後（before / after）の全カラム JSON を
-- tx_change_buffer へ自動記録する。
--
-- 監査トリガー対象外テーブル（4 テーブル）:
-- - prefectures（専用バッチ・復旧スクリプトから冪等投入する読取専用マスター）
-- - tx_runtime_context（監査トリガー制御用インフラテーブル）
-- - tx_change_buffer（監査変更バッファテーブル）
-- - applied_recovery_transactions（復旧先 DB の適用済みリプレイ管理テーブル）
--
-- スキーマ定義と監査トリガー間のカラム乖離は、PRAGMA table_info ⇔ トリガー自動照合テスト
-- （T-02）によって構造的に検出・防止する。

-- =============================================================================
-- 1. users
-- =============================================================================

CREATE TRIGGER audit_users_insert
AFTER INSERT ON users
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'users',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'username', NEW.username,
            'email_hash', NEW.email_hash,
            'password_hash', NEW.password_hash,
            'display_name', NEW.display_name,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at,
            'terminated_at', NEW.terminated_at
        )
    );
END;

CREATE TRIGGER audit_users_update
AFTER UPDATE ON users
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'users',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'username', OLD.username,
            'email_hash', OLD.email_hash,
            'password_hash', OLD.password_hash,
            'display_name', OLD.display_name,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at,
            'terminated_at', OLD.terminated_at
        ),
        json_object(
            'id', NEW.id,
            'username', NEW.username,
            'email_hash', NEW.email_hash,
            'password_hash', NEW.password_hash,
            'display_name', NEW.display_name,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at,
            'terminated_at', NEW.terminated_at
        )
    );
END;

CREATE TRIGGER audit_users_delete
AFTER DELETE ON users
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'users',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'username', OLD.username,
            'email_hash', OLD.email_hash,
            'password_hash', OLD.password_hash,
            'display_name', OLD.display_name,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at,
            'terminated_at', OLD.terminated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 2. beekeepers
-- =============================================================================

CREATE TRIGGER audit_beekeepers_insert
AFTER INSERT ON beekeepers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'beekeepers',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'founding_year', NEW.founding_year,
            'location_prefecture_id', NEW.location_prefecture_id,
            'location_city', NEW.location_city,
            'website_url', NEW.website_url,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_beekeepers_update
AFTER UPDATE ON beekeepers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'beekeepers',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'founding_year', OLD.founding_year,
            'location_prefecture_id', OLD.location_prefecture_id,
            'location_city', OLD.location_city,
            'website_url', OLD.website_url,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'founding_year', NEW.founding_year,
            'location_prefecture_id', NEW.location_prefecture_id,
            'location_city', NEW.location_city,
            'website_url', NEW.website_url,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_beekeepers_delete
AFTER DELETE ON beekeepers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'beekeepers',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'founding_year', OLD.founding_year,
            'location_prefecture_id', OLD.location_prefecture_id,
            'location_city', OLD.location_city,
            'website_url', OLD.website_url,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 3. flowers
-- =============================================================================

CREATE TRIGGER audit_flowers_insert
AFTER INSERT ON flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flowers',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'scientific_name', NEW.scientific_name,
            'short_note', NEW.short_note,
            'flower_type', NEW.flower_type,
            'image_path', NEW.image_path,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_flowers_update
AFTER UPDATE ON flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flowers',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'scientific_name', OLD.scientific_name,
            'short_note', OLD.short_note,
            'flower_type', OLD.flower_type,
            'image_path', OLD.image_path,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'scientific_name', NEW.scientific_name,
            'short_note', NEW.short_note,
            'flower_type', NEW.flower_type,
            'image_path', NEW.image_path,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_flowers_delete
AFTER DELETE ON flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flowers',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'scientific_name', OLD.scientific_name,
            'short_note', OLD.short_note,
            'flower_type', OLD.flower_type,
            'image_path', OLD.image_path,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 4. flower_aliases
-- =============================================================================

CREATE TRIGGER audit_flower_aliases_insert
AFTER INSERT ON flower_aliases
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_aliases',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'alias', NEW.alias
        )
    );
END;

CREATE TRIGGER audit_flower_aliases_update
AFTER UPDATE ON flower_aliases
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_aliases',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'alias', OLD.alias
        ),
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'alias', NEW.alias
        )
    );
END;

CREATE TRIGGER audit_flower_aliases_delete
AFTER DELETE ON flower_aliases
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_aliases',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'alias', OLD.alias
        ),
        NULL
    );
END;

-- =============================================================================
-- 5. flower_colors
-- =============================================================================

CREATE TRIGGER audit_flower_colors_insert
AFTER INSERT ON flower_colors
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_colors',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'color', NEW.color
        )
    );
END;

CREATE TRIGGER audit_flower_colors_update
AFTER UPDATE ON flower_colors
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_colors',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'color', OLD.color
        ),
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'color', NEW.color
        )
    );
END;

CREATE TRIGGER audit_flower_colors_delete
AFTER DELETE ON flower_colors
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_colors',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'color', OLD.color
        ),
        NULL
    );
END;

-- =============================================================================
-- 6. flower_origin_regions
-- =============================================================================

CREATE TRIGGER audit_flower_origin_regions_insert
AFTER INSERT ON flower_origin_regions
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_origin_regions',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'region', NEW.region
        )
    );
END;

CREATE TRIGGER audit_flower_origin_regions_update
AFTER UPDATE ON flower_origin_regions
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_origin_regions',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'region', OLD.region
        ),
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'region', NEW.region
        )
    );
END;

CREATE TRIGGER audit_flower_origin_regions_delete
AFTER DELETE ON flower_origin_regions
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_origin_regions',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'region', OLD.region
        ),
        NULL
    );
END;

-- =============================================================================
-- 7. flower_bloom_months
-- =============================================================================

CREATE TRIGGER audit_flower_bloom_months_insert
AFTER INSERT ON flower_bloom_months
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_bloom_months',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'month', NEW.month
        )
    );
END;

CREATE TRIGGER audit_flower_bloom_months_update
AFTER UPDATE ON flower_bloom_months
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_bloom_months',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'month', OLD.month
        ),
        json_object(
            'id', NEW.id,
            'flower_id', NEW.flower_id,
            'month', NEW.month
        )
    );
END;

CREATE TRIGGER audit_flower_bloom_months_delete
AFTER DELETE ON flower_bloom_months
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'flower_bloom_months',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'flower_id', OLD.flower_id,
            'month', OLD.month
        ),
        NULL
    );
END;

-- =============================================================================
-- 8. honey_products
-- =============================================================================

CREATE TRIGGER audit_honey_products_insert
AFTER INSERT ON honey_products
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_products',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'beekeeper_id', NEW.beekeeper_id,
            'honey_type', NEW.honey_type,
            'origin_country', NEW.origin_country,
            'origin_region', NEW.origin_region,
            'origin_city', NEW.origin_city,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_products_update
AFTER UPDATE ON honey_products
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_products',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'beekeeper_id', OLD.beekeeper_id,
            'honey_type', OLD.honey_type,
            'origin_country', OLD.origin_country,
            'origin_region', OLD.origin_region,
            'origin_city', OLD.origin_city,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'beekeeper_id', NEW.beekeeper_id,
            'honey_type', NEW.honey_type,
            'origin_country', NEW.origin_country,
            'origin_region', NEW.origin_region,
            'origin_city', NEW.origin_city,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_products_delete
AFTER DELETE ON honey_products
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_products',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'beekeeper_id', OLD.beekeeper_id,
            'honey_type', OLD.honey_type,
            'origin_country', OLD.origin_country,
            'origin_region', OLD.origin_region,
            'origin_city', OLD.origin_city,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 9. honey_product_flowers
-- =============================================================================

CREATE TRIGGER audit_honey_product_flowers_insert
AFTER INSERT ON honey_product_flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_product_flowers',
        'INSERT',
        json_object('product_id', NEW.product_id, 'flower_id', NEW.flower_id),
        NULL,
        json_object(
            'product_id', NEW.product_id,
            'flower_id', NEW.flower_id
        )
    );
END;

CREATE TRIGGER audit_honey_product_flowers_update
AFTER UPDATE ON honey_product_flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_product_flowers',
        'UPDATE',
        json_object('product_id', NEW.product_id, 'flower_id', NEW.flower_id),
        json_object(
            'product_id', OLD.product_id,
            'flower_id', OLD.flower_id
        ),
        json_object(
            'product_id', NEW.product_id,
            'flower_id', NEW.flower_id
        )
    );
END;

CREATE TRIGGER audit_honey_product_flowers_delete
AFTER DELETE ON honey_product_flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_product_flowers',
        'DELETE',
        json_object('product_id', OLD.product_id, 'flower_id', OLD.flower_id),
        json_object(
            'product_id', OLD.product_id,
            'flower_id', OLD.flower_id
        ),
        NULL
    );
END;

-- =============================================================================
-- 10. honey_product_variants
-- =============================================================================

CREATE TRIGGER audit_honey_product_variants_insert
AFTER INSERT ON honey_product_variants
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_product_variants',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'product_id', NEW.product_id,
            'variant_label', NEW.variant_label,
            'harvest_year', NEW.harvest_year,
            'volume_grams', NEW.volume_grams,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_product_variants_update
AFTER UPDATE ON honey_product_variants
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_product_variants',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'product_id', OLD.product_id,
            'variant_label', OLD.variant_label,
            'harvest_year', OLD.harvest_year,
            'volume_grams', OLD.volume_grams,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'product_id', NEW.product_id,
            'variant_label', NEW.variant_label,
            'harvest_year', NEW.harvest_year,
            'volume_grams', NEW.volume_grams,
            'note', NEW.note,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_product_variants_delete
AFTER DELETE ON honey_product_variants
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_product_variants',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'product_id', OLD.product_id,
            'variant_label', OLD.variant_label,
            'harvest_year', OLD.harvest_year,
            'volume_grams', OLD.volume_grams,
            'note', OLD.note,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 11. honey_bottles
-- =============================================================================

CREATE TRIGGER audit_honey_bottles_insert
AFTER INSERT ON honey_bottles
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottles',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'product_id', NEW.product_id,
            'variant_id', NEW.variant_id,
            'serial_number', NEW.serial_number,
            'user_management_number', NEW.user_management_number,
            'purchased_on', NEW.purchased_on,
            'purchase_place', NEW.purchase_place,
            'archived_at', NEW.archived_at,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_bottles_update
AFTER UPDATE ON honey_bottles
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottles',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'product_id', OLD.product_id,
            'variant_id', OLD.variant_id,
            'serial_number', OLD.serial_number,
            'user_management_number', OLD.user_management_number,
            'purchased_on', OLD.purchased_on,
            'purchase_place', OLD.purchase_place,
            'archived_at', OLD.archived_at,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'id', NEW.id,
            'owner_user_id', NEW.owner_user_id,
            'product_id', NEW.product_id,
            'variant_id', NEW.variant_id,
            'serial_number', NEW.serial_number,
            'user_management_number', NEW.user_management_number,
            'purchased_on', NEW.purchased_on,
            'purchase_place', NEW.purchase_place,
            'archived_at', NEW.archived_at,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_bottles_delete
AFTER DELETE ON honey_bottles
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottles',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'owner_user_id', OLD.owner_user_id,
            'product_id', OLD.product_id,
            'variant_id', OLD.variant_id,
            'serial_number', OLD.serial_number,
            'user_management_number', OLD.user_management_number,
            'purchased_on', OLD.purchased_on,
            'purchase_place', OLD.purchase_place,
            'archived_at', OLD.archived_at,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 12. honey_bottle_product_snapshots
-- =============================================================================

CREATE TRIGGER audit_honey_bottle_product_snapshots_insert
AFTER INSERT ON honey_bottle_product_snapshots
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_product_snapshots',
        'INSERT',
        json_object('honey_bottle_id', NEW.honey_bottle_id),
        NULL,
        json_object(
            'honey_bottle_id', NEW.honey_bottle_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'beekeeper_name_jp', NEW.beekeeper_name_jp,
            'beekeeper_name_en', NEW.beekeeper_name_en,
            'honey_type', NEW.honey_type,
            'origin_country', NEW.origin_country,
            'origin_region', NEW.origin_region,
            'origin_city', NEW.origin_city,
            'variant_label', NEW.variant_label,
            'harvest_year', NEW.harvest_year,
            'volume_grams', NEW.volume_grams,
            'product_note', NEW.product_note,
            'variant_note', NEW.variant_note,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_bottle_product_snapshots_update
AFTER UPDATE ON honey_bottle_product_snapshots
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_product_snapshots',
        'UPDATE',
        json_object('honey_bottle_id', NEW.honey_bottle_id),
        json_object(
            'honey_bottle_id', OLD.honey_bottle_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'beekeeper_name_jp', OLD.beekeeper_name_jp,
            'beekeeper_name_en', OLD.beekeeper_name_en,
            'honey_type', OLD.honey_type,
            'origin_country', OLD.origin_country,
            'origin_region', OLD.origin_region,
            'origin_city', OLD.origin_city,
            'variant_label', OLD.variant_label,
            'harvest_year', OLD.harvest_year,
            'volume_grams', OLD.volume_grams,
            'product_note', OLD.product_note,
            'variant_note', OLD.variant_note,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'honey_bottle_id', NEW.honey_bottle_id,
            'name_jp', NEW.name_jp,
            'name_en', NEW.name_en,
            'beekeeper_name_jp', NEW.beekeeper_name_jp,
            'beekeeper_name_en', NEW.beekeeper_name_en,
            'honey_type', NEW.honey_type,
            'origin_country', NEW.origin_country,
            'origin_region', NEW.origin_region,
            'origin_city', NEW.origin_city,
            'variant_label', NEW.variant_label,
            'harvest_year', NEW.harvest_year,
            'volume_grams', NEW.volume_grams,
            'product_note', NEW.product_note,
            'variant_note', NEW.variant_note,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_bottle_product_snapshots_delete
AFTER DELETE ON honey_bottle_product_snapshots
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_product_snapshots',
        'DELETE',
        json_object('honey_bottle_id', OLD.honey_bottle_id),
        json_object(
            'honey_bottle_id', OLD.honey_bottle_id,
            'name_jp', OLD.name_jp,
            'name_en', OLD.name_en,
            'beekeeper_name_jp', OLD.beekeeper_name_jp,
            'beekeeper_name_en', OLD.beekeeper_name_en,
            'honey_type', OLD.honey_type,
            'origin_country', OLD.origin_country,
            'origin_region', OLD.origin_region,
            'origin_city', OLD.origin_city,
            'variant_label', OLD.variant_label,
            'harvest_year', OLD.harvest_year,
            'volume_grams', OLD.volume_grams,
            'product_note', OLD.product_note,
            'variant_note', OLD.variant_note,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 13. honey_bottle_flowers
-- =============================================================================

CREATE TRIGGER audit_honey_bottle_flowers_insert
AFTER INSERT ON honey_bottle_flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_flowers',
        'INSERT',
        json_object('honey_bottle_id', NEW.honey_bottle_id, 'flower_id', NEW.flower_id),
        NULL,
        json_object(
            'honey_bottle_id', NEW.honey_bottle_id,
            'flower_id', NEW.flower_id
        )
    );
END;

CREATE TRIGGER audit_honey_bottle_flowers_update
AFTER UPDATE ON honey_bottle_flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_flowers',
        'UPDATE',
        json_object('honey_bottle_id', NEW.honey_bottle_id, 'flower_id', NEW.flower_id),
        json_object(
            'honey_bottle_id', OLD.honey_bottle_id,
            'flower_id', OLD.flower_id
        ),
        json_object(
            'honey_bottle_id', NEW.honey_bottle_id,
            'flower_id', NEW.flower_id
        )
    );
END;

CREATE TRIGGER audit_honey_bottle_flowers_delete
AFTER DELETE ON honey_bottle_flowers
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_flowers',
        'DELETE',
        json_object('honey_bottle_id', OLD.honey_bottle_id, 'flower_id', OLD.flower_id),
        json_object(
            'honey_bottle_id', OLD.honey_bottle_id,
            'flower_id', OLD.flower_id
        ),
        NULL
    );
END;

-- =============================================================================
-- 14. honey_observations
-- =============================================================================

CREATE TRIGGER audit_honey_observations_insert
AFTER INSERT ON honey_observations
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_observations',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'honey_bottle_id', NEW.honey_bottle_id,
            'owner_user_id', NEW.owner_user_id,
            'observed_at', NEW.observed_at,
            'color_category', NEW.color_category,
            'color_hex', NEW.color_hex,
            'color_note', NEW.color_note,
            'aroma_intensity', NEW.aroma_intensity,
            'aroma_type', NEW.aroma_type,
            'aroma_note', NEW.aroma_note,
            'sweetness_intensity', NEW.sweetness_intensity,
            'acidity', NEW.acidity,
            'mouthfeel', NEW.mouthfeel,
            'finish', NEW.finish,
            'taste_note', NEW.taste_note,
            'crystallization_level', NEW.crystallization_level,
            'crystal_texture', NEW.crystal_texture,
            'preference', NEW.preference,
            'usage', NEW.usage,
            'tags', NEW.tags,
            'memo', NEW.memo,
            'created_at', NEW.created_at
        )
    );
END;

CREATE TRIGGER audit_honey_observations_update
AFTER UPDATE ON honey_observations
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_observations',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'honey_bottle_id', OLD.honey_bottle_id,
            'owner_user_id', OLD.owner_user_id,
            'observed_at', OLD.observed_at,
            'color_category', OLD.color_category,
            'color_hex', OLD.color_hex,
            'color_note', OLD.color_note,
            'aroma_intensity', OLD.aroma_intensity,
            'aroma_type', OLD.aroma_type,
            'aroma_note', OLD.aroma_note,
            'sweetness_intensity', OLD.sweetness_intensity,
            'acidity', OLD.acidity,
            'mouthfeel', OLD.mouthfeel,
            'finish', OLD.finish,
            'taste_note', OLD.taste_note,
            'crystallization_level', OLD.crystallization_level,
            'crystal_texture', OLD.crystal_texture,
            'preference', OLD.preference,
            'usage', OLD.usage,
            'tags', OLD.tags,
            'memo', OLD.memo,
            'created_at', OLD.created_at
        ),
        json_object(
            'id', NEW.id,
            'honey_bottle_id', NEW.honey_bottle_id,
            'owner_user_id', NEW.owner_user_id,
            'observed_at', NEW.observed_at,
            'color_category', NEW.color_category,
            'color_hex', NEW.color_hex,
            'color_note', NEW.color_note,
            'aroma_intensity', NEW.aroma_intensity,
            'aroma_type', NEW.aroma_type,
            'aroma_note', NEW.aroma_note,
            'sweetness_intensity', NEW.sweetness_intensity,
            'acidity', NEW.acidity,
            'mouthfeel', NEW.mouthfeel,
            'finish', NEW.finish,
            'taste_note', NEW.taste_note,
            'crystallization_level', NEW.crystallization_level,
            'crystal_texture', NEW.crystal_texture,
            'preference', NEW.preference,
            'usage', NEW.usage,
            'tags', NEW.tags,
            'memo', NEW.memo,
            'created_at', NEW.created_at
        )
    );
END;

CREATE TRIGGER audit_honey_observations_delete
AFTER DELETE ON honey_observations
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_observations',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'honey_bottle_id', OLD.honey_bottle_id,
            'owner_user_id', OLD.owner_user_id,
            'observed_at', OLD.observed_at,
            'color_category', OLD.color_category,
            'color_hex', OLD.color_hex,
            'color_note', OLD.color_note,
            'aroma_intensity', OLD.aroma_intensity,
            'aroma_type', OLD.aroma_type,
            'aroma_note', OLD.aroma_note,
            'sweetness_intensity', OLD.sweetness_intensity,
            'acidity', OLD.acidity,
            'mouthfeel', OLD.mouthfeel,
            'finish', OLD.finish,
            'taste_note', OLD.taste_note,
            'crystallization_level', OLD.crystallization_level,
            'crystal_texture', OLD.crystal_texture,
            'preference', OLD.preference,
            'usage', OLD.usage,
            'tags', OLD.tags,
            'memo', OLD.memo,
            'created_at', OLD.created_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 15. honey_bottle_memos
-- =============================================================================

CREATE TRIGGER audit_honey_bottle_memos_insert
AFTER INSERT ON honey_bottle_memos
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_memos',
        'INSERT',
        json_object('id', NEW.id),
        NULL,
        json_object(
            'id', NEW.id,
            'honey_bottle_id', NEW.honey_bottle_id,
            'owner_user_id', NEW.owner_user_id,
            'body', NEW.body,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_bottle_memos_update
AFTER UPDATE ON honey_bottle_memos
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_memos',
        'UPDATE',
        json_object('id', NEW.id),
        json_object(
            'id', OLD.id,
            'honey_bottle_id', OLD.honey_bottle_id,
            'owner_user_id', OLD.owner_user_id,
            'body', OLD.body,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'id', NEW.id,
            'honey_bottle_id', NEW.honey_bottle_id,
            'owner_user_id', NEW.owner_user_id,
            'body', NEW.body,
            'created_at', NEW.created_at,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_honey_bottle_memos_delete
AFTER DELETE ON honey_bottle_memos
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'honey_bottle_memos',
        'DELETE',
        json_object('id', OLD.id),
        json_object(
            'id', OLD.id,
            'honey_bottle_id', OLD.honey_bottle_id,
            'owner_user_id', OLD.owner_user_id,
            'body', OLD.body,
            'created_at', OLD.created_at,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 16. user_bottle_sequences
-- =============================================================================

CREATE TRIGGER audit_user_bottle_sequences_insert
AFTER INSERT ON user_bottle_sequences
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'user_bottle_sequences',
        'INSERT',
        json_object('user_id', NEW.user_id),
        NULL,
        json_object(
            'user_id', NEW.user_id,
            'last_serial', NEW.last_serial,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_user_bottle_sequences_update
AFTER UPDATE ON user_bottle_sequences
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'user_bottle_sequences',
        'UPDATE',
        json_object('user_id', NEW.user_id),
        json_object(
            'user_id', OLD.user_id,
            'last_serial', OLD.last_serial,
            'updated_at', OLD.updated_at
        ),
        json_object(
            'user_id', NEW.user_id,
            'last_serial', NEW.last_serial,
            'updated_at', NEW.updated_at
        )
    );
END;

CREATE TRIGGER audit_user_bottle_sequences_delete
AFTER DELETE ON user_bottle_sequences
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'user_bottle_sequences',
        'DELETE',
        json_object('user_id', OLD.user_id),
        json_object(
            'user_id', OLD.user_id,
            'last_serial', OLD.last_serial,
            'updated_at', OLD.updated_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 17. db_transactions
-- =============================================================================

CREATE TRIGGER audit_db_transactions_insert
AFTER INSERT ON db_transactions
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'db_transactions',
        'INSERT',
        json_object('commit_seq', NEW.commit_seq),
        NULL,
        json_object(
            'commit_seq', NEW.commit_seq,
            'transaction_id', NEW.transaction_id,
            'operation_id', NEW.operation_id,
            'operation_name', NEW.operation_name,
            'actor_user_id', NEW.actor_user_id,
            'created_at', NEW.created_at
        )
    );
END;

CREATE TRIGGER audit_db_transactions_update
AFTER UPDATE ON db_transactions
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'db_transactions',
        'UPDATE',
        json_object('commit_seq', NEW.commit_seq),
        json_object(
            'commit_seq', OLD.commit_seq,
            'transaction_id', OLD.transaction_id,
            'operation_id', OLD.operation_id,
            'operation_name', OLD.operation_name,
            'actor_user_id', OLD.actor_user_id,
            'created_at', OLD.created_at
        ),
        json_object(
            'commit_seq', NEW.commit_seq,
            'transaction_id', NEW.transaction_id,
            'operation_id', NEW.operation_id,
            'operation_name', NEW.operation_name,
            'actor_user_id', NEW.actor_user_id,
            'created_at', NEW.created_at
        )
    );
END;

CREATE TRIGGER audit_db_transactions_delete
AFTER DELETE ON db_transactions
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'db_transactions',
        'DELETE',
        json_object('commit_seq', OLD.commit_seq),
        json_object(
            'commit_seq', OLD.commit_seq,
            'transaction_id', OLD.transaction_id,
            'operation_id', OLD.operation_id,
            'operation_name', OLD.operation_name,
            'actor_user_id', OLD.actor_user_id,
            'created_at', OLD.created_at
        ),
        NULL
    );
END;

-- =============================================================================
-- 18. idempotency_keys
-- =============================================================================

CREATE TRIGGER audit_idempotency_keys_insert
AFTER INSERT ON idempotency_keys
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'idempotency_keys',
        'INSERT',
        json_object('owner_user_id', NEW.owner_user_id, 'request_id', NEW.request_id),
        NULL,
        json_object(
            'owner_user_id', NEW.owner_user_id,
            'request_id', NEW.request_id,
            'operation_name', NEW.operation_name,
            'fingerprint_version', NEW.fingerprint_version,
            'command_fingerprint', NEW.command_fingerprint,
            'response_json', NEW.response_json,
            'commit_seq', NEW.commit_seq,
            'created_at', NEW.created_at
        )
    );
END;

CREATE TRIGGER audit_idempotency_keys_update
AFTER UPDATE ON idempotency_keys
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'idempotency_keys',
        'UPDATE',
        json_object('owner_user_id', NEW.owner_user_id, 'request_id', NEW.request_id),
        json_object(
            'owner_user_id', OLD.owner_user_id,
            'request_id', OLD.request_id,
            'operation_name', OLD.operation_name,
            'fingerprint_version', OLD.fingerprint_version,
            'command_fingerprint', OLD.command_fingerprint,
            'response_json', OLD.response_json,
            'commit_seq', OLD.commit_seq,
            'created_at', OLD.created_at
        ),
        json_object(
            'owner_user_id', NEW.owner_user_id,
            'request_id', NEW.request_id,
            'operation_name', NEW.operation_name,
            'fingerprint_version', NEW.fingerprint_version,
            'command_fingerprint', NEW.command_fingerprint,
            'response_json', NEW.response_json,
            'commit_seq', NEW.commit_seq,
            'created_at', NEW.created_at
        )
    );
END;

CREATE TRIGGER audit_idempotency_keys_delete
AFTER DELETE ON idempotency_keys
FOR EACH ROW
WHEN COALESCE((SELECT replay_mode FROM tx_runtime_context WHERE id = 1), 0) = 0
BEGIN
    INSERT INTO tx_change_buffer (table_name, op, record_key_json, before_json, after_json)
    VALUES (
        'idempotency_keys',
        'DELETE',
        json_object('owner_user_id', OLD.owner_user_id, 'request_id', OLD.request_id),
        json_object(
            'owner_user_id', OLD.owner_user_id,
            'request_id', OLD.request_id,
            'operation_name', OLD.operation_name,
            'fingerprint_version', OLD.fingerprint_version,
            'command_fingerprint', OLD.command_fingerprint,
            'response_json', OLD.response_json,
            'commit_seq', OLD.commit_seq,
            'created_at', OLD.created_at
        ),
        NULL
    );
END;
