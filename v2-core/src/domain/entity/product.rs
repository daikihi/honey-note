//! 販売カタログの共通商品マスターエンティティ（`HoneyProduct`）。
//!
//! 責務・不変条件（Invariants）:
//! - ユーザー所有（`owner_user_id`）のカタログ商品を表す。
//! - 商品名（`name_jp`）は必須、産地 3 階層（`origin_country` / `origin_region` / `origin_city`）や
//!   養蜂家参照・補足は任意（未知は `None`）。
//! - `updated_at >= created_at` を満たす。

use crate::clock::JstDateTime;
use crate::domain::id::{BeekeeperId, FlowerId, ProductId, UserId};
use crate::domain::values::{BottleMemoBody, HoneyProductName};
use crate::error::DomainValidationError;

/// `honey_products` および `honey_product_flowers` に対応する商品マスターエンティティ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyProduct {
    pub id: ProductId,
    pub owner_user_id: UserId,
    pub name_jp: HoneyProductName,
    pub name_en: Option<HoneyProductName>,
    pub beekeeper_id: Option<BeekeeperId>,
    pub honey_type: Option<String>,
    pub origin_country: Option<String>,
    pub origin_region: Option<String>,
    pub origin_city: Option<String>,
    pub flower_ids: Vec<FlowerId>,
    pub note: Option<BottleMemoBody>,
    pub created_at: JstDateTime,
    pub updated_at: JstDateTime,
}

impl HoneyProduct {
    /// 指定ユーザーが本商品の所有者であることを検証する。
    pub fn ensure_owned_by(&self, actor: UserId) -> Result<(), DomainValidationError> {
        if self.owner_user_id != actor {
            return Err(DomainValidationError::new(
                "owner_user_id",
                "OWNERSHIP_MISMATCH",
                "actor does not own this honey product",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::HoneyProduct;
    use crate::clock::JstDateTime;
    use crate::domain::id::{ProductId, UserId};
    use crate::domain::values::HoneyProductName;

    /// HoneyProduct の所有者一致を許可し、他ユーザーからの操作を OWNERSHIP_MISMATCH で拒否すること
    #[test]
    fn enforces_product_ownership() {
        let now: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("valid ts");
        let owner: UserId = UserId::new(1).expect("owner");
        let other: UserId = UserId::new(2).expect("other");
        let product: HoneyProduct = HoneyProduct {
            id: ProductId::new(10).expect("product id"),
            owner_user_id: owner,
            name_jp: HoneyProductName::from_input("アカシア蜂蜜").expect("name"),
            name_en: None,
            beekeeper_id: None,
            honey_type: None,
            origin_country: Some("日本".to_string()),
            origin_region: Some("長野県".to_string()),
            origin_city: Some("松本市".to_string()),
            flower_ids: Vec::new(),
            note: None,
            created_at: now,
            updated_at: now,
        };

        assert!(product.ensure_owned_by(owner).is_ok());
        assert_eq!(
            product.ensure_owned_by(other).expect_err("other rejected").code,
            "OWNERSHIP_MISMATCH"
        );
    }
}
