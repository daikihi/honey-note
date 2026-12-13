//! 実 SQLite ＋実マイグレーションを用いた DB Round-trip・データ整合性・制約検証テスト。
//!
//! 検証対象:
//! - T-03 / T-04: Domain 値オブジェクト群の `Some` / `None`・境界値・JST `+09:00`・日付のみ Round-trip
//! - T-05: DB へ直接挿入した破損値（未 Trim・NFD・制御文字・UTC 日時・不正購入日・未知 enum 等）を
//!         自動修復せず `DataIntegrityError` として拒否すること
//! - T-14: `user_management_number` の同一ユーザー重複拒否（大文字/小文字区別）・別ユーザー許容・複数 `NULL` 許容

mod common;

use common::TestDb;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use v2_core::clock::JstDateTime;
use v2_core::domain::values::{
    Acidity, AromaIntensity, BottleMemoBody, CrystalTexture, CrystallizationLevel, Finish,
    HarvestYear, HoneyProductName, Mouthfeel, ObservationPreference, PositiveGrams, PurchaseDate,
    PurchasePlace, SerialNumber, SweetnessIntensity, UserManagementNumber, VariantLabel,
};
use v2_core::error::{CoreError, DataIntegrityError, DbConstraintKind};

/// [T-03/T-04] 全ドメイン値オブジェクトの Some/None・境界値・JST 日時・日付のみが実 SQLite で完全 Round-trip すること
#[tokio::test]
async fn round_trip_domain_values_with_some_and_none_through_real_sqlite() {
    let db: TestDb = TestDb::new().await;
    let now: JstDateTime =
        JstDateTime::from_ymd_hms_millis(2026, 12, 12, 1, 30, 45, 500).expect("valid jst");
    let now_str: String = now.to_rfc3339_millis();

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('rt_user', 'rt_e', 'rt_p', ?, ?) RETURNING id",
    )
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&db.pool)
    .await
    .expect("insert user");

    let product_name: HoneyProductName =
        HoneyProductName::from_input("  信州か\u{3099}アカシア🍯  ").expect("valid name");
    let product_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, name_en, origin_city, created_at, updated_at) \
         VALUES (?, ?, NULL, '松本市', ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_name.as_str())
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&db.pool)
    .await
    .expect("insert product");

    let variant_label: VariantLabel = VariantLabel::from_input("特大ドラム缶").expect("label");
    let harvest_year: HarvestYear = HarvestYear::new(9999).expect("max harvest year");
    let volume_grams: PositiveGrams = PositiveGrams::new(u32::MAX).expect("max u32 grams");
    let variant_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants \
         (owner_user_id, product_id, variant_label, harvest_year, volume_grams, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_id)
    .bind(variant_label.as_str())
    .bind(harvest_year.as_db_i64())
    .bind(volume_grams.as_db_i64())
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&db.pool)
    .await
    .expect("insert variant");

    let serial: SerialNumber = SerialNumber::new(1_234_567).expect("7-digit serial");
    let purchased_on: PurchaseDate =
        PurchaseDate::from_input_str("2024-02-29").expect("leap day");
    let purchase_place: PurchasePlace =
        PurchasePlace::from_input("長野県松本市 道の駅").expect("place");
    let bottle_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, user_management_number, purchased_on, purchase_place, archived_at, created_at, updated_at) \
         VALUES (?, ?, ?, ?, NULL, ?, ?, NULL, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(product_id)
    .bind(variant_id)
    .bind(serial.to_db_i64().expect("fits i64"))
    .bind(purchased_on.to_yyyy_mm_dd())
    .bind(purchase_place.as_str())
    .bind(&now_str)
    .bind(&now_str)
    .fetch_one(&db.pool)
    .await
    .expect("insert bottle");

    let memo_body: BottleMemoBody =
        BottleMemoBody::from_input(" 1行目\r\n\t2行目 ").expect("multiline memo");
    let pref: ObservationPreference = ObservationPreference::new(5).expect("pref 5");
    sqlx::query(
        "INSERT INTO honey_observations \
         (honey_bottle_id, owner_user_id, observed_at, aroma_intensity, sweetness_intensity, acidity, mouthfeel, finish, crystallization_level, crystal_texture, preference, memo, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(bottle_id)
    .bind(user_id)
    .bind(&now_str)
    .bind(AromaIntensity::Distinctive.as_str())
    .bind(SweetnessIntensity::VeryStrong.as_str())
    .bind(Acidity::Light.as_str())
    .bind(Mouthfeel::Thick.as_str())
    .bind(Finish::Long.as_str())
    .bind(CrystallizationLevel::Partial.as_str())
    .bind(CrystalTexture::Creamy.as_str())
    .bind(pref.as_db_i64())
    .bind(memo_body.as_str())
    .bind(&now_str)
    .execute(&db.pool)
    .await
    .expect("insert observation");

    // 読み戻し Round-trip 検証（Product / Variant / Bottle / Observation）
    let prod_row: SqliteRow =
        sqlx::query("SELECT name_jp, name_en, created_at FROM honey_products WHERE id = ?")
            .bind(product_id)
            .fetch_one(&db.pool)
            .await
            .expect("fetch product");
    let loaded_name: HoneyProductName = HoneyProductName::from_db_str(
        prod_row.get::<String, _>("name_jp").as_str(),
        "honey_products",
        "name_jp",
    )
    .expect("restore name_jp");
    assert_eq!(loaded_name, product_name);
    assert_eq!(loaded_name.as_str(), "信州がアカシア🍯");
    assert!(prod_row.get::<Option<String>, _>("name_en").is_none());
    assert_eq!(
        JstDateTime::from_db_str(
            prod_row.get::<String, _>("created_at").as_str(),
            "honey_products",
            "created_at"
        )
        .expect("restore jst"),
        now
    );

    let var_row: SqliteRow = sqlx::query(
        "SELECT variant_label, harvest_year, volume_grams FROM honey_product_variants WHERE id = ?",
    )
    .bind(variant_id)
    .fetch_one(&db.pool)
    .await
    .expect("fetch variant");
    assert_eq!(
        VariantLabel::from_db_str(
            var_row.get::<String, _>("variant_label").as_str(),
            "honey_product_variants",
            "variant_label"
        )
        .expect("restore label"),
        variant_label
    );
    assert_eq!(
        HarvestYear::from_db_i64(
            var_row.get::<i64, _>("harvest_year"),
            "honey_product_variants",
            "harvest_year"
        )
        .expect("restore year"),
        harvest_year
    );
    assert_eq!(
        PositiveGrams::from_db_i64(
            var_row.get::<i64, _>("volume_grams"),
            "honey_product_variants",
            "volume_grams"
        )
        .expect("restore grams"),
        volume_grams
    );

    let bottle_row: SqliteRow = sqlx::query(
        "SELECT serial_number, user_management_number, purchased_on, purchase_place, archived_at \
         FROM honey_bottles WHERE id = ?",
    )
    .bind(bottle_id)
    .fetch_one(&db.pool)
    .await
    .expect("fetch bottle");
    assert_eq!(
        SerialNumber::from_db_i64(
            bottle_row.get::<i64, _>("serial_number"),
            "honey_bottles",
            "serial_number"
        )
        .expect("restore serial"),
        serial
    );
    assert!(bottle_row
        .get::<Option<String>, _>("user_management_number")
        .is_none());
    assert!(bottle_row.get::<Option<String>, _>("archived_at").is_none());
    assert_eq!(
        PurchaseDate::from_db_str(
            bottle_row.get::<String, _>("purchased_on").as_str(),
            "honey_bottles",
            "purchased_on"
        )
        .expect("restore date"),
        purchased_on
    );
    assert_eq!(
        PurchasePlace::from_db_str(
            bottle_row.get::<String, _>("purchase_place").as_str(),
            "honey_bottles",
            "purchase_place"
        )
        .expect("restore place"),
        purchase_place
    );

    let obs_row: SqliteRow = sqlx::query(
        "SELECT aroma_intensity, sweetness_intensity, acidity, mouthfeel, finish, \
                crystallization_level, crystal_texture, preference, memo \
         FROM honey_observations WHERE honey_bottle_id = ?",
    )
    .bind(bottle_id)
    .fetch_one(&db.pool)
    .await
    .expect("fetch observation");
    assert_eq!(
        AromaIntensity::from_db_str(
            obs_row.get::<String, _>("aroma_intensity").as_str(),
            "honey_observations",
            "aroma_intensity"
        )
        .expect("aroma"),
        AromaIntensity::Distinctive
    );
    assert_eq!(
        SweetnessIntensity::from_db_str(
            obs_row.get::<String, _>("sweetness_intensity").as_str(),
            "honey_observations",
            "sweetness_intensity"
        )
        .expect("sweetness"),
        SweetnessIntensity::VeryStrong
    );
    assert_eq!(
        Acidity::from_db_str(
            obs_row.get::<String, _>("acidity").as_str(),
            "honey_observations",
            "acidity"
        )
        .expect("acidity"),
        Acidity::Light
    );
    assert_eq!(
        Mouthfeel::from_db_str(
            obs_row.get::<String, _>("mouthfeel").as_str(),
            "honey_observations",
            "mouthfeel"
        )
        .expect("mouthfeel"),
        Mouthfeel::Thick
    );
    assert_eq!(
        Finish::from_db_str(
            obs_row.get::<String, _>("finish").as_str(),
            "honey_observations",
            "finish"
        )
        .expect("finish"),
        Finish::Long
    );
    assert_eq!(
        CrystallizationLevel::from_db_str(
            obs_row.get::<String, _>("crystallization_level").as_str(),
            "honey_observations",
            "crystallization_level"
        )
        .expect("cryst level"),
        CrystallizationLevel::Partial
    );
    assert_eq!(
        CrystalTexture::from_db_str(
            obs_row.get::<String, _>("crystal_texture").as_str(),
            "honey_observations",
            "crystal_texture"
        )
        .expect("cryst texture"),
        CrystalTexture::Creamy
    );
    assert_eq!(
        ObservationPreference::from_db_i64(
            obs_row.get::<i64, _>("preference"),
            "honey_observations",
            "preference"
        )
        .expect("pref"),
        pref
    );
    assert_eq!(
        BottleMemoBody::from_db_str(
            obs_row.get::<String, _>("memo").as_str(),
            "honey_observations",
            "memo"
        )
        .expect("memo"),
        memo_body
    );
}

/// [T-05] DB へ直接入れた破損データ（未 Trim・NFD・改行混入・UTC 日時・不正購入日・未知 enum）を自動修復せず DataIntegrityError にすること
#[tokio::test]
async fn corrupted_db_records_return_data_integrity_error_without_silent_repair() {
    let db: TestDb = TestDb::new().await;
    // 意図的に UTC ('Z') 文字列を直接 DB へ格納する。
    let bad_utc_ts: &str = "2026-12-12T00:00:00.000Z";

    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('corrupt_user', 'corrupt_e', 'corrupt_p', ?, ?) RETURNING id",
    )
    .bind(bad_utc_ts)
    .bind(bad_utc_ts)
    .fetch_one(&db.pool)
    .await
    .expect("direct insert corrupted utc user");

    // 1. 未 Trim 文字列・NFD 結合文字を直接 DB へ格納する。
    let p1_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, '  未トリム蜂蜜  ', ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(bad_utc_ts)
    .bind(bad_utc_ts)
    .fetch_one(&db.pool)
    .await
    .expect("direct insert untrimmed name");

    let p2_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind("か\u{3099}蜂蜜") // NFD 分解のまま直接格納
    .bind(bad_utc_ts)
    .bind(bad_utc_ts)
    .fetch_one(&db.pool)
    .await
    .expect("direct insert nfd name");

    let v_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(p1_id)
    .bind(bad_utc_ts)
    .bind(bad_utc_ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert variant");

    // 2. 不正形式の購入日（length=10 のスラッシュ区切り）と改行入り購入場所を直接格納。
    let b_id: i64 = sqlx::query_scalar(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, purchased_on, purchase_place, created_at, updated_at) \
         VALUES (?, ?, ?, 1, '2026/12/12', ?, ?, ?) RETURNING id",
    )
    .bind(user_id)
    .bind(p1_id)
    .bind(v_id)
    .bind("道の駅\n1号店")
    .bind(bad_utc_ts)
    .bind(bad_utc_ts)
    .fetch_one(&db.pool)
    .await
    .expect("direct insert corrupted bottle");

    // 3. 未知の感覚評価 raw 値を直接格納。
    sqlx::query(
        "INSERT INTO honey_observations (honey_bottle_id, owner_user_id, observed_at, aroma_intensity, created_at) \
         VALUES (?, ?, ?, 'unknown_level', ?)",
    )
    .bind(b_id)
    .bind(user_id)
    .bind(bad_utc_ts)
    .bind(bad_utc_ts)
    .execute(&db.pool)
    .await
    .expect("direct insert unknown aroma_intensity");

    // すべて自動 Trim / NFC / 変換されず DataIntegrityError で失敗することを確認する。
    let p1_name: String = sqlx::query_scalar("SELECT name_jp FROM honey_products WHERE id = ?")
        .bind(p1_id)
        .fetch_one(&db.pool)
        .await
        .expect("load p1");
    let untrimmed_err: DataIntegrityError =
        HoneyProductName::from_db_str(&p1_name, "honey_products", "name_jp")
            .expect_err("untrimmed DB value must fail with DataIntegrityError");
    assert_eq!(untrimmed_err.field, "name_jp");

    let p2_name: String = sqlx::query_scalar("SELECT name_jp FROM honey_products WHERE id = ?")
        .bind(p2_id)
        .fetch_one(&db.pool)
        .await
        .expect("load p2");
    assert!(HoneyProductName::from_db_str(&p2_name, "honey_products", "name_jp").is_err());

    let bottle_row: SqliteRow = sqlx::query(
        "SELECT purchased_on, purchase_place, created_at FROM honey_bottles WHERE id = ?",
    )
    .bind(b_id)
    .fetch_one(&db.pool)
    .await
    .expect("load bottle");
    assert!(PurchaseDate::from_db_str(
        bottle_row.get::<String, _>("purchased_on").as_str(),
        "honey_bottles",
        "purchased_on"
    )
    .is_err());
    assert!(PurchasePlace::from_db_str(
        bottle_row.get::<String, _>("purchase_place").as_str(),
        "honey_bottles",
        "purchase_place"
    )
    .is_err());
    assert!(JstDateTime::from_db_str(
        bottle_row.get::<String, _>("created_at").as_str(),
        "honey_bottles",
        "created_at"
    )
    .is_err());

    let bad_aroma: String = sqlx::query_scalar(
        "SELECT aroma_intensity FROM honey_observations WHERE honey_bottle_id = ?",
    )
    .bind(b_id)
    .fetch_one(&db.pool)
    .await
    .expect("load aroma");
    assert!(
        AromaIntensity::from_db_str(&bad_aroma, "honey_observations", "aroma_intensity").is_err()
    );
}

/// [T-14] user_management_number は同一ユーザー内で大文字/小文字区別の一意性を強制し、別ユーザー同名および複数 NULL を許容すること
#[tokio::test]
async fn user_management_number_enforces_per_user_case_sensitive_uniqueness_and_allows_multiple_nulls() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-12T01:30:00.000+09:00";

    let u1: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('u1', 'e1', 'p1', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert u1");

    let u2: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('u2', 'e2', 'p2', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert u2");

    let p1: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'P1', ?, ?) RETURNING id",
    )
    .bind(u1)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("p1");
    let v1: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(u1)
    .bind(p1)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("v1");

    let p2: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'P2', ?, ?) RETURNING id",
    )
    .bind(u2)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("p2");
    let v2: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(u2)
    .bind(p2)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("v2");

    // 1. 同一ユーザーで複数の NULL 管理番号を許容する。
    for serial in [1_i64, 2_i64] {
        sqlx::query(
            "INSERT INTO honey_bottles \
             (owner_user_id, product_id, variant_id, serial_number, user_management_number, created_at, updated_at) \
             VALUES (?, ?, ?, ?, NULL, ?, ?)",
        )
        .bind(u1)
        .bind(p1)
        .bind(v1)
        .bind(serial)
        .bind(ts)
        .bind(ts)
        .execute(&db.pool)
        .await
        .expect("multiple NULL user_management_number must succeed");
    }

    // 2. 同一ユーザーで "BOX-01" と "box-01"（大文字/小文字区別）はどちらも登録可能。
    let upper: UserManagementNumber = UserManagementNumber::from_input("BOX-01").expect("upper");
    let lower: UserManagementNumber = UserManagementNumber::from_input("box-01").expect("lower");

    sqlx::query(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, user_management_number, created_at, updated_at) \
         VALUES (?, ?, ?, 3, ?, ?, ?)",
    )
    .bind(u1)
    .bind(p1)
    .bind(v1)
    .bind(upper.as_str())
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("BOX-01 for u1");

    sqlx::query(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, user_management_number, created_at, updated_at) \
         VALUES (?, ?, ?, 4, ?, ?, ?)",
    )
    .bind(u1)
    .bind(p1)
    .bind(v1)
    .bind(lower.as_str())
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("box-01 for u1 must succeed (case-sensitive)");

    // 3. 同一ユーザーで "BOX-01" の重複は UNIQUE 制約違反になる。
    let dup_err: sqlx::Error = sqlx::query(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, user_management_number, created_at, updated_at) \
         VALUES (?, ?, ?, 5, ?, ?, ?)",
    )
    .bind(u1)
    .bind(p1)
    .bind(v1)
    .bind(upper.as_str())
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("duplicate BOX-01 for same user must fail");

    match CoreError::from_sqlx(dup_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Unique),
        other => panic!("expected DbConstraint(Unique), got {other:?}"),
    }

    // 4. 別ユーザーであれば同じ "BOX-01" を登録可能。
    sqlx::query(
        "INSERT INTO honey_bottles \
         (owner_user_id, product_id, variant_id, serial_number, user_management_number, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?, ?)",
    )
    .bind(u2)
    .bind(p2)
    .bind(v2)
    .bind(upper.as_str())
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("same management number for different user must succeed");
}

/// 同一ユーザー内の養蜂場名（beekeepers.name_jp）重複を UNIQUE 制約で拒否し、別ユーザー同名は許容すること
#[tokio::test]
async fn beekeeper_name_enforces_per_user_uniqueness_and_allows_other_users() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-12T12:25:00.000+09:00";

    let u1: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('bk_u1', 'bk_e1', 'bk_p1', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert u1");

    let u2: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('bk_u2', 'bk_e2', 'bk_p2', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert u2");

    sqlx::query(
        "INSERT INTO beekeepers (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, '山田養蜂場', ?, ?)",
    )
    .bind(u1)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("first beekeeper for u1");

    // 同一ユーザーでの同名登録は UNIQUE 制約違反。
    let dup_err: sqlx::Error = sqlx::query(
        "INSERT INTO beekeepers (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, '山田養蜂場', ?, ?)",
    )
    .bind(u1)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("duplicate beekeeper name for same user must fail");

    match CoreError::from_sqlx(dup_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Unique),
        other => panic!("expected DbConstraint(Unique), got {other:?}"),
    }

    // 別ユーザーであれば同名養蜂場を登録可能。
    sqlx::query(
        "INSERT INTO beekeepers (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, '山田養蜂場', ?, ?)",
    )
    .bind(u2)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("same beekeeper name for different user must succeed");
}

/// users.display_name が NULL・1〜50 文字を許容し、空文字および 51 文字以上を CHECK 制約で拒否すること
#[tokio::test]
async fn user_display_name_enforces_1_to_50_char_check_constraint() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-12T12:25:00.000+09:00";

    // NULL および 50 文字ちょうどは許容。
    let fifty_chars: String = "あ".repeat(50);
    sqlx::query(
        "INSERT INTO users (username, email_hash, password_hash, display_name, created_at, updated_at) \
         VALUES ('dn_ok_null', 'dn_e1', 'dn_p1', NULL, ?, ?)",
    )
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("NULL display_name must succeed");

    sqlx::query(
        "INSERT INTO users (username, email_hash, password_hash, display_name, created_at, updated_at) \
         VALUES ('dn_ok_50', 'dn_e2', 'dn_p2', ?, ?, ?)",
    )
    .bind(&fifty_chars)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("50-char display_name must succeed");

    // 空文字は CHECK 違反。
    let empty_err: sqlx::Error = sqlx::query(
        "INSERT INTO users (username, email_hash, password_hash, display_name, created_at, updated_at) \
         VALUES ('dn_empty', 'dn_e3', 'dn_p3', '', ?, ?)",
    )
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("empty display_name must fail CHECK");
    match CoreError::from_sqlx(empty_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Check),
        other => panic!("expected DbConstraint(Check), got {other:?}"),
    }

    // 51 文字は CHECK 違反。
    let fifty_one_chars: String = "あ".repeat(51);
    let over_err: sqlx::Error = sqlx::query(
        "INSERT INTO users (username, email_hash, password_hash, display_name, created_at, updated_at) \
         VALUES ('dn_over_51', 'dn_e4', 'dn_p4', ?, ?, ?)",
    )
    .bind(&fifty_one_chars)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("51-char display_name must fail CHECK");
    match CoreError::from_sqlx(over_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::Check),
        other => panic!("expected DbConstraint(Check), got {other:?}"),
    }
}

/// [Major #1] ボトルの (variant_id, product_id, owner_user_id) 複合 FK が商品・バリエーション・所有者の不一致を拒否すること
#[tokio::test]
async fn verify_bottle_composite_fk_rejects_mismatched_product_variant_or_owner() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-12T12:35:00.000+09:00";

    let u1: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('fk_u1', 'fk_e1', 'fk_p1', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let u2: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('fk_u2', 'fk_e2', 'fk_p2', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let p1: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'U1商品', ?, ?) RETURNING id",
    )
    .bind(u1)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let p2: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, 'U2商品', ?, ?) RETURNING id",
    )
    .bind(u2)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    // Variant 作成時も別ユーザー所有の商品への紐づけは複合 FK で拒否される。
    let cross_var_err: sqlx::Error = sqlx::query(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?)",
    )
    .bind(u1)
    .bind(p2)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("variant owner must match parent product owner");
    match CoreError::from_sqlx(cross_var_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::ForeignKey),
        other => panic!("expected ForeignKey error, got {other:?}"),
    }

    let v2: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(u2)
    .bind(p2)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    // ユーザー 1 の商品 p1 とユーザー 2 の商品 p2 に属するバリエーション v2 の組み合わせを拒否。
    let cross_bottle_err: sqlx::Error = sqlx::query(
        "INSERT INTO honey_bottles (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?)",
    )
    .bind(u1)
    .bind(p1)
    .bind(v2)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("mismatched (variant_id, product_id, owner_user_id) must be rejected by composite FK");

    match CoreError::from_sqlx(cross_bottle_err) {
        CoreError::DbConstraint(c) => assert_eq!(c.kind, DbConstraintKind::ForeignKey),
        other => panic!("expected ForeignKey error, got {other:?}"),
    }
}

/// [Major #2] ボトル連番の不変性・高水位の非減少および削除禁止・既発行連番の再登録禁止を DB レベルで強制すること
#[tokio::test]
async fn verify_bottle_serial_immutability_and_sequence_high_water_protection() {
    let db: TestDb = TestDb::new().await;
    let ts: &str = "2026-12-12T12:40:00.000+09:00";

    let u1: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('seq_u1', 'seq_e1', 'seq_p1', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let u2: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email_hash, password_hash, created_at, updated_at) \
         VALUES ('seq_u2', 'seq_e2', 'seq_p2', ?, ?) RETURNING id",
    )
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let p1: i64 = sqlx::query_scalar(
        "INSERT INTO honey_products (owner_user_id, name_jp, created_at, updated_at) \
         VALUES (?, '連番商品', ?, ?) RETURNING id",
    )
    .bind(u1)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let v1: i64 = sqlx::query_scalar(
        "INSERT INTO honey_product_variants (owner_user_id, product_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(u1)
    .bind(p1)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    // 1. 連番 1 のボトルを登録し、高水位を 1 へ進める。
    let b1: i64 = sqlx::query_scalar(
        "INSERT INTO honey_bottles (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?) RETURNING id",
    )
    .bind(u1)
    .bind(p1)
    .bind(v1)
    .bind(ts)
    .bind(ts)
    .fetch_one(&db.pool)
    .await
    .expect("insert serial 1");

    sqlx::query(
        "INSERT INTO user_bottle_sequences (user_id, last_serial, updated_at) VALUES (?, 1, ?)",
    )
    .bind(u1)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("record high-water mark 1");

    // 2. ボトルの通常項目（purchase_place）更新は許可される。
    sqlx::query("UPDATE honey_bottles SET purchase_place = '道の駅' WHERE id = ?")
        .bind(b1)
        .execute(&db.pool)
        .await
        .expect("updating non-immutable bottle fields must succeed");

    // 3. 既存ボトルの serial_number 変更は拒否される。
    let serial_upd_err: sqlx::Error =
        sqlx::query("UPDATE honey_bottles SET serial_number = 2 WHERE id = ?")
            .bind(b1)
            .execute(&db.pool)
            .await
            .expect_err("mutating serial_number must be rejected");
    assert!(serial_upd_err.to_string().contains("immutable"));

    // 4. 高水位の減少・所有者 user_id の変更・行削除はいずれも拒否される。
    let dec_err: sqlx::Error =
        sqlx::query("UPDATE user_bottle_sequences SET last_serial = 0 WHERE user_id = ?")
            .bind(u1)
            .execute(&db.pool)
            .await
            .expect_err("decreasing last_serial must be rejected");
    assert!(dec_err.to_string().contains("cannot decrease"));

    let reassign_user_err: sqlx::Error =
        sqlx::query("UPDATE user_bottle_sequences SET user_id = ? WHERE user_id = ?")
            .bind(u2)
            .bind(u1)
            .execute(&db.pool)
            .await
            .expect_err("reassigning user_bottle_sequences.user_id must be rejected");
    assert!(reassign_user_err.to_string().contains("cannot be modified"));

    let del_seq_err: sqlx::Error =
        sqlx::query("DELETE FROM user_bottle_sequences WHERE user_id = ?")
            .bind(u1)
            .execute(&db.pool)
            .await
            .expect_err("deleting sequence row must be rejected");
    assert!(del_seq_err.to_string().contains("cannot be deleted"));

    // 5. ボトル 1 を削除しても、既発行の連番 1（<= last_serial）の再登録は拒否される。
    sqlx::query("DELETE FROM honey_bottles WHERE id = ?")
        .bind(b1)
        .execute(&db.pool)
        .await
        .expect("delete bottle 1");

    let reuse_err: sqlx::Error = sqlx::query(
        "INSERT INTO honey_bottles (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?)",
    )
    .bind(u1)
    .bind(p1)
    .bind(v1)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect_err("reusing issued serial_number <= last_serial must be rejected");
    assert!(reuse_err.to_string().contains("must exceed"));

    // 6. 新しい連番 2（> last_serial）の登録と高水位の増加（1 -> 2）は成功する。
    sqlx::query(
        "INSERT INTO honey_bottles (owner_user_id, product_id, variant_id, serial_number, created_at, updated_at) \
         VALUES (?, ?, ?, 2, ?, ?)",
    )
    .bind(u1)
    .bind(p1)
    .bind(v1)
    .bind(ts)
    .bind(ts)
    .execute(&db.pool)
    .await
    .expect("inserting new serial 2 > last_serial must succeed");

    sqlx::query("UPDATE user_bottle_sequences SET last_serial = 2, updated_at = ? WHERE user_id = ?")
        .bind(ts)
        .bind(u1)
        .execute(&db.pool)
        .await
        .expect("increasing last_serial must succeed");
}
