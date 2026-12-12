//! 蜂蜜ボトルの観察履歴エンティティ（`HoneyObservation`, 追記型・別 Aggregate Root）。
//!
//! 不変条件（Invariants、設計仕様 §2.1・§2.3）:
//! - すべての観察属性および `memo` が `None` となる空の観察は禁止する（メモのみの観察は可能）。
//! - `Archived` 状態のボトルに対して新規観察を追加してはならない。
//! - 感覚評価 7 項目は既存 v1 既知 raw 値に基づく型安全 enum で保持する。

use crate::clock::JstDateTime;
use crate::domain::entity::HoneyBottle;
use crate::domain::id::{HoneyBottleId, ObservationId, UserId};
use crate::domain::values::{
    Acidity, AromaIntensity, BottleMemoBody, CrystalTexture, CrystallizationLevel, Finish,
    Mouthfeel, ObservationPreference, SweetnessIntensity,
};
use crate::error::{DataIntegrityError, DomainValidationError};

/// 観察 1 件に含まれる感覚評価・色・用途・メモ属性群。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObservationAttributes {
    pub color_category: Option<String>,
    pub color_hex: Option<String>,
    pub color_note: Option<BottleMemoBody>,
    pub aroma_intensity: Option<AromaIntensity>,
    pub aroma_type: Option<String>,
    pub aroma_note: Option<BottleMemoBody>,
    pub sweetness_intensity: Option<SweetnessIntensity>,
    pub acidity: Option<Acidity>,
    pub mouthfeel: Option<Mouthfeel>,
    pub finish: Option<Finish>,
    pub taste_note: Option<BottleMemoBody>,
    pub crystallization_level: Option<CrystallizationLevel>,
    pub crystal_texture: Option<CrystalTexture>,
    pub preference: Option<ObservationPreference>,
    pub usage: Option<String>,
    pub tags: Option<String>,
    pub memo: Option<BottleMemoBody>,
}

impl ObservationAttributes {
    /// すべての観察属性と `memo` が未設定（空観察）かどうかを返す。
    pub fn is_empty(&self) -> bool {
        self.color_category.is_none()
            && self.color_hex.is_none()
            && self.color_note.is_none()
            && self.aroma_intensity.is_none()
            && self.aroma_type.is_none()
            && self.aroma_note.is_none()
            && self.sweetness_intensity.is_none()
            && self.acidity.is_none()
            && self.mouthfeel.is_none()
            && self.finish.is_none()
            && self.taste_note.is_none()
            && self.crystallization_level.is_none()
            && self.crystal_texture.is_none()
            && self.preference.is_none()
            && self.usage.is_none()
            && self.tags.is_none()
            && self.memo.is_none()
    }
}

/// `honey_observations` に対応する追記型観察エンティティ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyObservation {
    pub id: ObservationId,
    pub honey_bottle_id: HoneyBottleId,
    pub owner_user_id: UserId,
    pub observed_at: JstDateTime,
    pub attributes: ObservationAttributes,
    pub created_at: JstDateTime,
}

impl HoneyObservation {
    /// 対象 `HoneyBottle` の所有権と `Active` 状態を検証した上で新規観察を構築する。
    pub fn new_for_bottle(
        id: ObservationId,
        bottle: &HoneyBottle,
        actor: UserId,
        observed_at: JstDateTime,
        attributes: ObservationAttributes,
        created_at: JstDateTime,
    ) -> Result<Self, DomainValidationError> {
        bottle.ensure_owned_by(actor)?;
        bottle.ensure_editable()?;
        if attributes.is_empty() {
            return Err(DomainValidationError::new(
                "observation",
                "EMPTY_OBSERVATION",
                "observation must contain at least one sensory attribute or memo",
            ));
        }

        Ok(Self {
            id,
            honey_bottle_id: bottle.id,
            owner_user_id: actor,
            observed_at,
            attributes,
            created_at,
        })
    }

    /// DB から復元する際に空観察でないことを検証する（空観察は `DataIntegrityError`）。
    pub fn from_persisted(
        id: ObservationId,
        honey_bottle_id: HoneyBottleId,
        owner_user_id: UserId,
        observed_at: JstDateTime,
        attributes: ObservationAttributes,
        created_at: JstDateTime,
    ) -> Result<Self, DataIntegrityError> {
        if attributes.is_empty() {
            return Err(DataIntegrityError::new(
                "honey_observations",
                "attributes",
                "persisted observation cannot have all sensory attributes and memo NULL",
            ));
        }
        Ok(Self {
            id,
            honey_bottle_id,
            owner_user_id,
            observed_at,
            attributes,
            created_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{HoneyObservation, ObservationAttributes};
    use crate::clock::JstDateTime;
    use crate::domain::entity::{HoneyBottle, HoneyBottleProductSnapshot, PurchaseInfo};
    use crate::domain::id::{HoneyBottleId, ObservationId, ProductId, UserId, VariantId};
    use crate::domain::values::{BottleMemoBody, HoneyProductName, SerialNumber};

    fn active_bottle(owner: UserId, now: JstDateTime) -> HoneyBottle {
        let bottle_id: HoneyBottleId = HoneyBottleId::new(1).unwrap();
        let snapshot: HoneyBottleProductSnapshot = HoneyBottleProductSnapshot {
            honey_bottle_id: bottle_id,
            name_jp: HoneyProductName::from_input("百花蜜").unwrap(),
            name_en: None,
            beekeeper_name_jp: None,
            beekeeper_name_en: None,
            honey_type: None,
            origin_country: None,
            origin_region: None,
            origin_city: None,
            flower_ids: Vec::new(),
            variant_label: None,
            harvest_year: None,
            volume_grams: None,
            product_note: None,
            variant_note: None,
            updated_at: now,
        };
        HoneyBottle::new_active(
            bottle_id,
            owner,
            ProductId::new(1).unwrap(),
            VariantId::new(1).unwrap(),
            SerialNumber::new(1).unwrap(),
            PurchaseInfo::default(),
            snapshot,
            now,
        )
        .unwrap()
    }

    /// 全属性・memo が空の観察を EMPTY_OBSERVATION で拒否し、メモのみ観察を許可すること
    #[test]
    fn rejects_empty_observation_and_allows_memo_only_observation() {
        let now: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).unwrap();
        let owner: UserId = UserId::new(1).unwrap();
        let bottle: HoneyBottle = active_bottle(owner, now);

        let empty_err = HoneyObservation::new_for_bottle(
            ObservationId::new(1).unwrap(),
            &bottle,
            owner,
            now,
            ObservationAttributes::default(),
            now,
        )
        .expect_err("empty observation must fail");
        assert_eq!(empty_err.code, "EMPTY_OBSERVATION");

        let memo_only: ObservationAttributes = ObservationAttributes {
            memo: Some(BottleMemoBody::from_input("紅茶によく合う").unwrap()),
            ..ObservationAttributes::default()
        };
        let obs: HoneyObservation = HoneyObservation::new_for_bottle(
            ObservationId::new(2).unwrap(),
            &bottle,
            owner,
            now,
            memo_only,
            now,
        )
        .expect("memo-only observation allowed");
        assert_eq!(obs.honey_bottle_id, bottle.id);
    }

    /// Archived 状態のボトルへの観察追加を ARCHIVED_BOTTLE_IMMUTABLE で拒否すること
    #[test]
    fn rejects_observation_on_archived_bottle() {
        let now: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).unwrap();
        let owner: UserId = UserId::new(1).unwrap();
        let mut bottle: HoneyBottle = active_bottle(owner, now);
        bottle.archive(now).unwrap();

        let attrs: ObservationAttributes = ObservationAttributes {
            memo: Some(BottleMemoBody::from_input("追記試行").unwrap()),
            ..ObservationAttributes::default()
        };
        let err = HoneyObservation::new_for_bottle(
            ObservationId::new(1).unwrap(),
            &bottle,
            owner,
            now,
            attrs,
            now,
        )
        .expect_err("archived bottle must reject observation");
        assert_eq!(err.code, "ARCHIVED_BOTTLE_IMMUTABLE");
    }
}
