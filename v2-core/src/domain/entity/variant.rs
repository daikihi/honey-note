//! 商品バリエーションマスターエンティティ（`HoneyProductVariant`）。
//!
//! 責務・不変条件（Invariants）:
//! - `HoneyProduct` の派生（採蜜年・内容量 g・ラベル）を表す 2 階層目マスター。
//! - 採蜜年・内容量・ラベルはすべて任意（未定時は `None` の既定 Variant を 1 件持てる）。

use crate::clock::JstDateTime;
use crate::domain::id::{ProductId, UserId, VariantId};
use crate::domain::values::{BottleMemoBody, HarvestYear, PositiveGrams, VariantLabel};
use crate::error::DomainValidationError;

/// `honey_product_variants` に対応する販売バリエーションエンティティ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyProductVariant {
    pub id: VariantId,
    pub owner_user_id: UserId,
    pub product_id: ProductId,
    pub variant_label: Option<VariantLabel>,
    pub harvest_year: Option<HarvestYear>,
    pub volume_grams: Option<PositiveGrams>,
    pub note: Option<BottleMemoBody>,
    pub created_at: JstDateTime,
    pub updated_at: JstDateTime,
}

impl HoneyProductVariant {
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
}

#[cfg(test)]
mod tests {
    use super::HoneyProductVariant;
    use crate::clock::JstDateTime;
    use crate::domain::id::{ProductId, UserId, VariantId};

    /// HoneyProductVariant の所有者一致を許可し、他ユーザーからの操作を拒否すること
    #[test]
    fn enforces_variant_ownership() {
        let now: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("valid ts");
        let owner: UserId = UserId::new(1).expect("owner");
        let other: UserId = UserId::new(2).expect("other");
        let variant: HoneyProductVariant = HoneyProductVariant {
            id: VariantId::new(100).expect("variant id"),
            owner_user_id: owner,
            product_id: ProductId::new(10).expect("product id"),
            variant_label: None,
            harvest_year: None,
            volume_grams: None,
            note: None,
            created_at: now,
            updated_at: now,
        };

        assert!(variant.ensure_owned_by(owner).is_ok());
        assert!(variant.ensure_owned_by(other).is_err());
    }
}
