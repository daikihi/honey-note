//! 商品バリエーションマスターエンティティ（`HoneyProductVariant`）。
//!
//! 責務・不変条件（Invariants）:
//! - `HoneyProduct` の派生（採蜜年・内容量 g・ラベル）を表す 2 階層目マスター。
//! - フィールドは非公開とし、`new` / `from_persisted` で `updated_at >= created_at` を強制する。

use crate::clock::JstDateTime;
use crate::domain::id::{ProductId, UserId, VariantId};
use crate::domain::values::{BottleMemoBody, HarvestYear, PositiveGrams, VariantLabel};
use crate::error::{DataIntegrityError, DomainValidationError};

/// `honey_product_variants` に対応する販売バリエーションエンティティ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyProductVariant {
    id: VariantId,
    owner_user_id: UserId,
    product_id: ProductId,
    variant_label: Option<VariantLabel>,
    harvest_year: Option<HarvestYear>,
    volume_grams: Option<PositiveGrams>,
    note: Option<BottleMemoBody>,
    created_at: JstDateTime,
    updated_at: JstDateTime,
}

impl HoneyProductVariant {
    /// 不変条件（`updated_at >= created_at`）を検証して新規 `HoneyProductVariant` を構築する。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: VariantId,
        owner_user_id: UserId,
        product_id: ProductId,
        variant_label: Option<VariantLabel>,
        harvest_year: Option<HarvestYear>,
        volume_grams: Option<PositiveGrams>,
        note: Option<BottleMemoBody>,
        created_at: JstDateTime,
        updated_at: JstDateTime,
    ) -> Result<Self, DomainValidationError> {
        if updated_at < created_at {
            return Err(DomainValidationError::new(
                "updated_at",
                "TIMESTAMP_ORDER_INVALID",
                "updated_at must be >= created_at",
            ));
        }
        Ok(Self {
            id,
            owner_user_id,
            product_id,
            variant_label,
            harvest_year,
            volume_grams,
            note,
            created_at,
            updated_at,
        })
    }

    /// DB 保存値から `updated_at >= created_at` を検証して `HoneyProductVariant` を復元する。
    #[allow(clippy::too_many_arguments)]
    pub fn from_persisted(
        id: VariantId,
        owner_user_id: UserId,
        product_id: ProductId,
        variant_label: Option<VariantLabel>,
        harvest_year: Option<HarvestYear>,
        volume_grams: Option<PositiveGrams>,
        note: Option<BottleMemoBody>,
        created_at: JstDateTime,
        updated_at: JstDateTime,
    ) -> Result<Self, DataIntegrityError> {
        if updated_at < created_at {
            return Err(DataIntegrityError::new(
                "honey_product_variants",
                "updated_at",
                "persisted updated_at cannot precede created_at",
            ));
        }
        Ok(Self {
            id,
            owner_user_id,
            product_id,
            variant_label,
            harvest_year,
            volume_grams,
            note,
            created_at,
            updated_at,
        })
    }

    /// 指定ユーザーが本バリエーションの所有者であることを検証する。
    pub fn ensure_owned_by(&self, actor: UserId) -> Result<(), DomainValidationError> {
        if self.owner_user_id != actor {
            return Err(DomainValidationError::new(
                "owner_user_id",
                "OWNERSHIP_MISMATCH",
                "actor does not own this honey product variant",
            ));
        }
        Ok(())
    }

    pub const fn id(&self) -> VariantId {
        self.id
    }

    pub const fn owner_user_id(&self) -> UserId {
        self.owner_user_id
    }

    pub const fn product_id(&self) -> ProductId {
        self.product_id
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

    pub fn note(&self) -> Option<&BottleMemoBody> {
        self.note.as_ref()
    }

    pub const fn created_at(&self) -> JstDateTime {
        self.created_at
    }

    pub const fn updated_at(&self) -> JstDateTime {
        self.updated_at
    }
}

#[cfg(test)]
mod tests {
    use super::HoneyProductVariant;
    use crate::clock::JstDateTime;
    use crate::domain::id::{ProductId, UserId, VariantId};

    /// HoneyProductVariant の所有者一致を許可し、他ユーザーからの操作および時刻逆転を拒否すること
    #[test]
    fn enforces_variant_ownership() {
        let t0: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("valid ts");
        let t1: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 11, 0, 0, 0).expect("valid ts");
        let owner: UserId = UserId::new(1).expect("owner");
        let other: UserId = UserId::new(2).expect("other");
        let variant: HoneyProductVariant = HoneyProductVariant::new(
            VariantId::new(100).expect("variant id"),
            owner,
            ProductId::new(10).expect("product id"),
            None,
            None,
            None,
            None,
            t0,
            t0,
        )
        .expect("valid variant");

        assert!(variant.ensure_owned_by(owner).is_ok());
        assert!(variant.ensure_owned_by(other).is_err());

        assert!(HoneyProductVariant::new(
            VariantId::new(100).unwrap(),
            owner,
            ProductId::new(10).unwrap(),
            None,
            None,
            None,
            None,
            t1,
            t0,
        )
        .is_err());
    }
}
