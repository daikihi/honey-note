//! ボトルのライフサイクル状態遷移（Active / Archived）・独立 Snapshot 編集の統合テスト（T-06）。

mod common;

use common::fake_clock::default_test_clock;
use std::sync::Arc;
use v2_core::clock::{Clock, FixedJstClock, JstDateTime};
use v2_core::domain::entity::{
    BottleStatus, HoneyBottle, HoneyBottleMemo, HoneyBottleProductSnapshot, HoneyObservation,
    HoneyProduct, HoneyProductVariant, ObservationAttributes, PurchaseInfo, StateTransitionOutcome,
};
use v2_core::domain::id::{
    BottleMemoId, FlowerId, HoneyBottleId, ObservationId, ProductId, UserId, VariantId,
};
use v2_core::domain::values::{
    BottleMemoBody, HarvestYear, HoneyProductName, PositiveGrams, SerialNumber, SingleLineText,
    UserManagementNumber,
};

/// [T-06] Archived 中は編集・観察追加・メモ更新を拒否し、無変更の Archive/Restore では updated_at を進めないこと
#[test]
fn bottle_lifecycle_blocks_edits_observations_and_memos_while_archived_and_preserves_timestamps_on_noop() {
    let clock: Arc<FixedJstClock> = default_test_clock();
    let t0: JstDateTime = clock.now();
    let owner: UserId = UserId::new(10).expect("owner");
    let product_id: ProductId = ProductId::new(1).expect("product id");
    let variant_id: VariantId = VariantId::new(2).expect("variant id");

    let product: HoneyProduct = HoneyProduct::new(
        product_id,
        owner,
        HoneyProductName::from_input("国産トチ蜂蜜").expect("name"),
        None,
        None,
        Some(SingleLineText::from_input("honey_type", "単花蜜").expect("type")),
        Some(SingleLineText::from_input("origin_country", "日本").expect("country")),
        Some(SingleLineText::from_input("origin_region", "秋田県").expect("region")),
        Some(SingleLineText::from_input("origin_city", "鹿角市").expect("city")),
        vec![FlowerId::new(5).expect("flower 5")],
        None,
        t0,
        t0,
    )
    .expect("product");
    let variant: HoneyProductVariant = HoneyProductVariant::new(
        variant_id,
        owner,
        product_id,
        None,
        Some(HarvestYear::new(2026).expect("year")),
        Some(PositiveGrams::new(250).expect("grams")),
        None,
        t0,
        t0,
    )
    .expect("variant");

    let bottle_id: HoneyBottleId = HoneyBottleId::new(100).expect("bottle id");
    let snapshot: HoneyBottleProductSnapshot =
        HoneyBottleProductSnapshot::from_product_and_variant(
            bottle_id, &product, &variant, None, None, t0,
        )
        .expect("snapshot");

    let mut bottle: HoneyBottle = HoneyBottle::new_active(
        bottle_id,
        owner,
        product_id,
        variant_id,
        SerialNumber::new(1).expect("serial"),
        PurchaseInfo::default(),
        snapshot,
        t0,
    )
    .expect("bottle");

    assert_eq!(bottle.display_management_number(), "U10-000001");
    assert_eq!(bottle.status(), BottleStatus::Active);

    // Active 状態では観察追加・メモ作成・管理番号編集が可能。
    let t1: JstDateTime = clock.advance_seconds(60);
    let obs: HoneyObservation = HoneyObservation::new_for_bottle(
        ObservationId::new(1).expect("obs id"),
        &bottle,
        owner,
        t1,
        ObservationAttributes {
            memo: Some(BottleMemoBody::from_input("開封直後、爽やか").expect("memo")),
            ..ObservationAttributes::default()
        },
        t1,
    )
    .expect("observation allowed while active");
    assert_eq!(obs.honey_bottle_id(), bottle_id);

    let mut memo: HoneyBottleMemo = HoneyBottleMemo::new_for_bottle(
        BottleMemoId::new(1).expect("memo id"),
        &bottle,
        owner,
        BottleMemoBody::from_input("冷暗所保管").expect("body"),
        t1,
    )
    .expect("memo allowed while active");

    // Archive 実行 -> Changed、updated_at と archived_at が t2 に更新。
    let t2: JstDateTime = clock.advance_seconds(60);
    assert_eq!(
        bottle.archive(t2).expect("archive"),
        StateTransitionOutcome::Changed
    );
    assert_eq!(bottle.archived_at(), Some(t2));
    assert_eq!(bottle.updated_at(), t2);

    // Archived 状態で再 Archive -> Unchanged、archived_at と updated_at は t2 のまま不変。
    let t3: JstDateTime = clock.advance_seconds(60);
    assert_eq!(
        bottle.archive(t3).expect("idempotent archive"),
        StateTransitionOutcome::Unchanged
    );
    assert_eq!(bottle.archived_at(), Some(t2));
    assert_eq!(bottle.updated_at(), t2);

    // Archived 中は編集・観察追加・メモ更新すべて拒否される。
    let mgmt: UserManagementNumber = UserManagementNumber::from_input("A-01").expect("mgmt");
    assert!(bottle
        .update_user_management_number(Some(mgmt.clone()), t3)
        .is_err());
    assert!(HoneyObservation::new_for_bottle(
        ObservationId::new(2).expect("obs 2"),
        &bottle,
        owner,
        t3,
        ObservationAttributes {
            memo: Some(BottleMemoBody::from_input("禁止").expect("memo")),
            ..ObservationAttributes::default()
        },
        t3,
    )
    .is_err());
    assert!(memo
        .update_body(
            &bottle,
            owner,
            BottleMemoBody::from_input("禁止更新").expect("body"),
            t3,
        )
        .is_err());

    // Restore 実行 -> Changed、再び編集可能。
    let t4: JstDateTime = clock.advance_seconds(60);
    assert_eq!(
        bottle.restore(t4).expect("restore"),
        StateTransitionOutcome::Changed
    );
    assert_eq!(bottle.status(), BottleStatus::Active);
    assert_eq!(bottle.archived_at(), None);
    assert_eq!(bottle.updated_at(), t4);

    // Active 状態で再 Restore -> Unchanged、updated_at は t4 のまま不変。
    let t5: JstDateTime = clock.advance_seconds(60);
    assert_eq!(
        bottle.restore(t5).expect("idempotent restore"),
        StateTransitionOutcome::Unchanged
    );
    assert_eq!(bottle.updated_at(), t4);

    // Restore 後は編集・メモ更新ともに成功する。
    bottle
        .update_user_management_number(Some(mgmt), t5)
        .expect("editable after restore");
    memo.update_body(
        &bottle,
        owner,
        BottleMemoBody::from_input("復元後に更新").expect("body"),
        t5,
    )
    .expect("memo editable after restore");
    assert_eq!(bottle.updated_at(), t5);
    assert_eq!(bottle.created_at(), t0);
}

/// [T-06] 同一 Variant から生成された 2 本のボトルは独立した Snapshot を持ち、一方の編集が他方に波及しないこと
#[test]
fn two_bottles_created_from_same_variant_have_independent_editable_snapshots() {
    let clock: Arc<FixedJstClock> = default_test_clock();
    let t0: JstDateTime = clock.now();
    let t1: JstDateTime = clock.advance_seconds(30);
    let owner: UserId = UserId::new(1).expect("owner");
    let product_id: ProductId = ProductId::new(10).expect("product");
    let variant_id: VariantId = VariantId::new(20).expect("variant");

    let product: HoneyProduct = HoneyProduct::new(
        product_id,
        owner,
        HoneyProductName::from_input("百花蜜").expect("name"),
        None,
        None,
        None,
        Some(SingleLineText::from_input("origin_country", "日本").expect("country")),
        None,
        None,
        vec![FlowerId::new(1).expect("f1")],
        None,
        t0,
        t0,
    )
    .expect("product");
    let variant: HoneyProductVariant = HoneyProductVariant::new(
        variant_id,
        owner,
        product_id,
        None,
        Some(HarvestYear::new(2026).expect("year")),
        Some(PositiveGrams::new(180).expect("grams")),
        None,
        t0,
        t0,
    )
    .expect("variant");

    let b1_id: HoneyBottleId = HoneyBottleId::new(1).expect("b1");
    let b2_id: HoneyBottleId = HoneyBottleId::new(2).expect("b2");
    let s1: HoneyBottleProductSnapshot = HoneyBottleProductSnapshot::from_product_and_variant(
        b1_id, &product, &variant, None, None, t0,
    )
    .expect("s1");
    let s2: HoneyBottleProductSnapshot = HoneyBottleProductSnapshot::from_product_and_variant(
        b2_id, &product, &variant, None, None, t0,
    )
    .expect("s2");

    let mut b1: HoneyBottle = HoneyBottle::new_active(
        b1_id,
        owner,
        product_id,
        variant_id,
        SerialNumber::new(1).expect("seq1"),
        PurchaseInfo::default(),
        s1,
        t0,
    )
    .expect("b1");
    let b2: HoneyBottle = HoneyBottle::new_active(
        b2_id,
        owner,
        product_id,
        variant_id,
        SerialNumber::new(2).expect("seq2"),
        PurchaseInfo::default(),
        s2,
        t0,
    )
    .expect("b2");

    // ボトル 1 のスナップショットを独立編集しても、ボトル 2 には一切影響しない。
    let edited_s1: HoneyBottleProductSnapshot = b1.product_snapshot().with_name_and_flowers(
        HoneyProductName::from_input("百花蜜（自家ブレンド記録）").expect("edited"),
        vec![FlowerId::new(1).unwrap(), FlowerId::new(2).unwrap()],
    );
    b1.update_product_snapshot(edited_s1, t1)
        .expect("update b1 snapshot");

    assert_eq!(
        b1.product_snapshot().name_jp().as_str(),
        "百花蜜（自家ブレンド記録）"
    );
    assert_eq!(
        b1.product_snapshot().flower_ids(),
        &[FlowerId::new(1).unwrap(), FlowerId::new(2).unwrap()]
    );
    assert_eq!(b2.product_snapshot().name_jp().as_str(), "百花蜜");
    assert_eq!(
        b2.product_snapshot().flower_ids(),
        &[FlowerId::new(1).unwrap()]
    );
}
