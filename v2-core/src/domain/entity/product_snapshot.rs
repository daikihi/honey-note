//! ボトル 1 本と 1:1 の商品スナップショット（`HoneyBottleProductSnapshot`）。
//!
//! 責務・不変条件（Invariants、設計仕様 §2.1・§2.2・Phase 0 §4.1）:
//! - ボトル作成時点の `HoneyProduct`・`HoneyProductVariant`・養蜂家名を **値として複製** する。
//! - 蜜源花は作成時の `flower_ids` を `honey_bottle_flowers` として複製し、以後はボトル単位で独立編集可能。
//! - フィールドは非公開とし、ボトル集約（`HoneyBottle::update_product_snapshot`）経由の検証付き更新を強制する。

use crate::clock::JstDateTime;
use crate::domain::entity::{HoneyProduct, HoneyProductVariant};
use crate::domain::id::{FlowerId, HoneyBottleId};
use crate::domain::values::{
    BottleMemoBody, HarvestYear, HoneyProductName, PositiveGrams, SingleLineText, VariantLabel,
};
use crate::error::DomainValidationError;

/// `honey_bottle_product_snapshots` および `honey_bottle_flowers` に対応する 1:1 スナップショット。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyBottleProductSnapshot {
    honey_bottle_id: HoneyBottleId,
    name_jp: HoneyProductName,
    name_en: Option<HoneyProductName>,
    beekeeper_name_jp: Option<HoneyProductName>,
    beekeeper_name_en: Option<HoneyProductName>,
    honey_type: Option<SingleLineText>,
    origin_country: Option<SingleLineText>,
    origin_region: Option<SingleLineText>,
    origin_city: Option<SingleLineText>,
    flower_ids: Vec<FlowerId>,
    variant_label: Option<VariantLabel>,
    harvest_year: Option<HarvestYear>,
    volume_grams: Option<PositiveGrams>,
    product_note: Option<BottleMemoBody>,
    variant_note: Option<BottleMemoBody>,
    updated_at: JstDateTime,
}

impl HoneyBottleProductSnapshot {
    /// 明示的な全項目（すべて値オブジェクト検証済み）からスナップショットを構築する。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        honey_bottle_id: HoneyBottleId,
        name_jp: HoneyProductName,
        name_en: Option<HoneyProductName>,
        beekeeper_name_jp: Option<HoneyProductName>,
        beekeeper_name_en: Option<HoneyProductName>,
        honey_type: Option<SingleLineText>,
        origin_country: Option<SingleLineText>,
        origin_region: Option<SingleLineText>,
        origin_city: Option<SingleLineText>,
        flower_ids: Vec<FlowerId>,
        variant_label: Option<VariantLabel>,
        harvest_year: Option<HarvestYear>,
        volume_grams: Option<PositiveGrams>,
        product_note: Option<BottleMemoBody>,
        variant_note: Option<BottleMemoBody>,
        updated_at: JstDateTime,
    ) -> Self {
        Self {
            honey_bottle_id,
            name_jp,
            name_en,
            beekeeper_name_jp,
            beekeeper_name_en,
            honey_type,
            origin_country,
            origin_region,
            origin_city,
            flower_ids,
            variant_label,
            harvest_year,
            volume_grams,
            product_note,
            variant_note,
            updated_at,
        }
    }

    /// `HoneyProduct` と `HoneyProductVariant`（および任意の養蜂家名）から独立した値スナップショットを生成する。
    ///
    /// `variant.product_id() != product.id()` または所有者不一致の場合は `DomainValidationError` を返す。
    pub fn from_product_and_variant(
        honey_bottle_id: HoneyBottleId,
        product: &HoneyProduct,
        variant: &HoneyProductVariant,
        beekeeper_name_jp: Option<HoneyProductName>,
        beekeeper_name_en: Option<HoneyProductName>,
        now: JstDateTime,
    ) -> Result<Self, DomainValidationError> {
        if variant.product_id() != product.id() {
            return Err(DomainValidationError::new(
                "variant_id",
                "VARIANT_PRODUCT_MISMATCH",
                "variant does not belong to the specified honey product",
            ));
        }
        if variant.owner_user_id() != product.owner_user_id() {
            return Err(DomainValidationError::new(
                "owner_user_id",
                "OWNERSHIP_MISMATCH",
                "product and variant owners must match",
            ));
        }

        Ok(Self {
            honey_bottle_id,
            name_jp: product.name_jp().clone(),
            name_en: product.name_en().cloned(),
            beekeeper_name_jp,
            beekeeper_name_en,
            honey_type: product.honey_type().cloned(),
            origin_country: product.origin_country().cloned(),
            origin_region: product.origin_region().cloned(),
            origin_city: product.origin_city().cloned(),
            flower_ids: product.flower_ids().to_vec(),
            variant_label: variant.variant_label().cloned(),
            harvest_year: variant.harvest_year(),
            volume_grams: variant.volume_grams(),
            product_note: product.note().cloned(),
            variant_note: variant.note().cloned(),
            updated_at: now,
        })
    }

    /// ボトル独立編集用に、商品名や花構成を差し替えた新しいスナップショット複製を返す。
    /// （実際の適用は `HoneyBottle::update_product_snapshot` を通じて `Active` 検証を受ける）
    pub fn with_name_and_flowers(
        &self,
        name_jp: HoneyProductName,
        flower_ids: Vec<FlowerId>,
    ) -> Self {
        let mut cloned: Self = self.clone();
        cloned.name_jp = name_jp;
        cloned.flower_ids = flower_ids;
        cloned
    }

    pub(crate) fn set_updated_at(&mut self, now: JstDateTime) {
        self.updated_at = now;
    }

    pub const fn honey_bottle_id(&self) -> HoneyBottleId {
        self.honey_bottle_id
    }

    pub fn name_jp(&self) -> &HoneyProductName {
        &self.name_jp
    }

    pub fn name_en(&self) -> Option<&HoneyProductName> {
        self.name_en.as_ref()
    }

    pub fn beekeeper_name_jp(&self) -> Option<&HoneyProductName> {
        self.beekeeper_name_jp.as_ref()
    }

    pub fn beekeeper_name_en(&self) -> Option<&HoneyProductName> {
        self.beekeeper_name_en.as_ref()
    }

    pub fn honey_type(&self) -> Option<&SingleLineText> {
        self.honey_type.as_ref()
    }

    pub fn origin_country(&self) -> Option<&SingleLineText> {
        self.origin_country.as_ref()
    }

    pub fn origin_region(&self) -> Option<&SingleLineText> {
        self.origin_region.as_ref()
    }

    pub fn origin_city(&self) -> Option<&SingleLineText> {
        self.origin_city.as_ref()
    }

    pub fn flower_ids(&self) -> &[FlowerId] {
        &self.flower_ids
    }

    pub fn variant_label(&self) -> Option<&VariantLabel> {
        self.variant_label.as_ref()
    }

    pub const fn harvest_year(&self) -> Option<HarvestYear> {
        self.harvest_year
    }

    pub const fn volume_grams(&self) -> Option<PositiveGrams> {
        self.volume_grams
    }

    pub fn product_note(&self) -> Option<&BottleMemoBody> {
        self.product_note.as_ref()
    }

    pub fn variant_note(&self) -> Option<&BottleMemoBody> {
        self.variant_note.as_ref()
    }

    pub const fn updated_at(&self) -> JstDateTime {
        self.updated_at
    }
}

#[cfg(test)]
mod tests {
    use super::HoneyBottleProductSnapshot;
    use crate::clock::JstDateTime;
    use crate::domain::entity::{HoneyProduct, HoneyProductVariant};
    use crate::domain::id::{FlowerId, HoneyBottleId, ProductId, UserId, VariantId};
    use crate::domain::values::{
        HarvestYear, HoneyProductName, PositiveGrams, SingleLineText, VariantLabel,
    };

    /// Product と Variant から値を独立複製し、後のマスター改変が Snapshot へ波及しないこと
    #[test]
    fn copies_values_independently_from_product_and_variant() {
        let t0: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("ts");
        let t1: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 11, 0, 0, 0).expect("ts");
        let owner: UserId = UserId::new(1).expect("owner");
        let product_id: ProductId = ProductId::new(10).expect("product id");
        let mut product: HoneyProduct = HoneyProduct::new(
            product_id,
            owner,
            HoneyProductName::from_input("信州アカシア").expect("name"),
            None,
            None,
            Some(SingleLineText::from_input("honey_type", "単花蜜").expect("type")),
            Some(SingleLineText::from_input("origin_country", "日本").expect("country")),
            Some(SingleLineText::from_input("origin_region", "長野県").expect("region")),
            Some(SingleLineText::from_input("origin_city", "松本市").expect("city")),
            vec![FlowerId::new(1).expect("f1")],
            None,
            t0,
            t0,
        )
        .expect("product");
        let variant: HoneyProductVariant = HoneyProductVariant::new(
            VariantId::new(20).expect("variant id"),
            owner,
            product_id,
            Some(VariantLabel::from_input("300g 瓶").expect("label")),
            Some(HarvestYear::new(2026).expect("year")),
            Some(PositiveGrams::new(300).expect("grams")),
            None,
            t0,
            t0,
        )
        .expect("variant");

        let snapshot: HoneyBottleProductSnapshot =
            HoneyBottleProductSnapshot::from_product_and_variant(
                HoneyBottleId::new(100).expect("bottle id"),
                &product,
                &variant,
                Some(HoneyProductName::from_input("松本養蜂場").expect("bk")),
                None,
                t0,
            )
            .expect("create snapshot");

        // 元 Product を書き換えても Snapshot は影響を受けない。
        product
            .update_catalog_info(
                HoneyProductName::from_input("改名後商品").expect("renamed"),
                vec![FlowerId::new(1).expect("f1"), FlowerId::new(2).expect("f2")],
                t1,
            )
            .expect("update master product");

        assert_eq!(snapshot.name_jp().as_str(), "信州アカシア");
        assert_eq!(
            snapshot.origin_city().map(SingleLineText::as_str),
            Some("松本市")
        );
        assert_eq!(snapshot.flower_ids(), &[FlowerId::new(1).expect("f1")]);
        assert_eq!(snapshot.harvest_year().expect("year").as_u16(), 2026);
        assert_eq!(snapshot.volume_grams().expect("grams").as_u32(), 300);
    }
}
