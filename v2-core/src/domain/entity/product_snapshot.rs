//! ボトル 1 本と 1:1 の商品スナップショット（`HoneyBottleProductSnapshot`）。
//!
//! 責務・不変条件（Invariants、設計仕様 §2.1・§2.2・Phase 0 §4.1）:
//! - ボトル作成時点の `HoneyProduct`・`HoneyProductVariant`・養蜂家名を **値として複製** する。
//! - 蜜源花は作成時の `flower_ids` を `honey_bottle_flowers` として複製し、以後はボトル単位で独立編集可能。
//! - マスターを後から変更しても既存ボトルのスナップショットには自動追従しない。

use crate::clock::JstDateTime;
use crate::domain::entity::{HoneyProduct, HoneyProductVariant};
use crate::domain::id::{FlowerId, HoneyBottleId};
use crate::domain::values::{
    BottleMemoBody, HarvestYear, HoneyProductName, PositiveGrams, VariantLabel,
};
use crate::error::DomainValidationError;

/// `honey_bottle_product_snapshots` および `honey_bottle_flowers` に対応する 1:1 スナップショット。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyBottleProductSnapshot {
    pub honey_bottle_id: HoneyBottleId,
    pub name_jp: HoneyProductName,
    pub name_en: Option<HoneyProductName>,
    pub beekeeper_name_jp: Option<HoneyProductName>,
    pub beekeeper_name_en: Option<HoneyProductName>,
    pub honey_type: Option<String>,
    pub origin_country: Option<String>,
    pub origin_region: Option<String>,
    pub origin_city: Option<String>,
    pub flower_ids: Vec<FlowerId>,
    pub variant_label: Option<VariantLabel>,
    pub harvest_year: Option<HarvestYear>,
    pub volume_grams: Option<PositiveGrams>,
    pub product_note: Option<BottleMemoBody>,
    pub variant_note: Option<BottleMemoBody>,
    pub updated_at: JstDateTime,
}

impl HoneyBottleProductSnapshot {
    /// `HoneyProduct` と `HoneyProductVariant`（および任意の養蜂家名）から独立した値スナップショットを生成する。
    ///
    /// `variant.product_id != product.id` または所有者不一致の場合は `DomainValidationError` を返す。
    pub fn from_product_and_variant(
        honey_bottle_id: HoneyBottleId,
        product: &HoneyProduct,
        variant: &HoneyProductVariant,
        beekeeper_name_jp: Option<HoneyProductName>,
        beekeeper_name_en: Option<HoneyProductName>,
        now: JstDateTime,
    ) -> Result<Self, DomainValidationError> {
        if variant.product_id != product.id {
            return Err(DomainValidationError::new(
                "variant_id",
                "VARIANT_PRODUCT_MISMATCH",
                "variant does not belong to the specified honey product",
            ));
        }
        if variant.owner_user_id != product.owner_user_id {
            return Err(DomainValidationError::new(
                "owner_user_id",
                "OWNERSHIP_MISMATCH",
                "product and variant owners must match",
            ));
        }

        Ok(Self {
            honey_bottle_id,
            name_jp: product.name_jp.clone(),
            name_en: product.name_en.clone(),
            beekeeper_name_jp,
            beekeeper_name_en,
            honey_type: product.honey_type.clone(),
            origin_country: product.origin_country.clone(),
            origin_region: product.origin_region.clone(),
            origin_city: product.origin_city.clone(),
            flower_ids: product.flower_ids.clone(),
            variant_label: variant.variant_label.clone(),
            harvest_year: variant.harvest_year,
            volume_grams: variant.volume_grams,
            product_note: product.note.clone(),
            variant_note: variant.note.clone(),
            updated_at: now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::HoneyBottleProductSnapshot;
    use crate::clock::JstDateTime;
    use crate::domain::entity::{HoneyProduct, HoneyProductVariant};
    use crate::domain::id::{FlowerId, HoneyBottleId, ProductId, UserId, VariantId};
    use crate::domain::values::{HarvestYear, HoneyProductName, PositiveGrams, VariantLabel};

    /// Product と Variant から値を独立複製し、後のマスター改変が Snapshot へ波及しないこと
    #[test]
    fn copies_values_independently_from_product_and_variant() {
        let now: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("ts");
        let owner: UserId = UserId::new(1).expect("owner");
        let product_id: ProductId = ProductId::new(10).expect("product id");
        let mut product: HoneyProduct = HoneyProduct {
            id: product_id,
            owner_user_id: owner,
            name_jp: HoneyProductName::from_input("信州アカシア").expect("name"),
            name_en: None,
            beekeeper_id: None,
            honey_type: Some("単花蜜".to_string()),
            origin_country: Some("日本".to_string()),
            origin_region: Some("長野県".to_string()),
            origin_city: Some("松本市".to_string()),
            flower_ids: vec![FlowerId::new(1).expect("f1")],
            note: None,
            created_at: now,
            updated_at: now,
        };
        let variant: HoneyProductVariant = HoneyProductVariant {
            id: VariantId::new(20).expect("variant id"),
            owner_user_id: owner,
            product_id,
            variant_label: Some(VariantLabel::from_input("300g 瓶").expect("label")),
            harvest_year: Some(HarvestYear::new(2026).expect("year")),
            volume_grams: Some(PositiveGrams::new(300).expect("grams")),
            note: None,
            created_at: now,
            updated_at: now,
        };

        let snapshot: HoneyBottleProductSnapshot =
            HoneyBottleProductSnapshot::from_product_and_variant(
                HoneyBottleId::new(100).expect("bottle id"),
                &product,
                &variant,
                Some(HoneyProductName::from_input("松本養蜂場").expect("bk")),
                None,
                now,
            )
            .expect("create snapshot");

        // 元 Product を書き換えても Snapshot は影響を受けない。
        product.name_jp = HoneyProductName::from_input("改名後商品").expect("renamed");
        product.flower_ids.push(FlowerId::new(2).expect("f2"));

        assert_eq!(snapshot.name_jp.as_str(), "信州アカシア");
        assert_eq!(snapshot.origin_city.as_deref(), Some("松本市"));
        assert_eq!(snapshot.flower_ids, vec![FlowerId::new(1).expect("f1")]);
        assert_eq!(snapshot.harvest_year.expect("year").as_u16(), 2026);
        assert_eq!(snapshot.volume_grams.expect("grams").as_u32(), 300);
    }
}
