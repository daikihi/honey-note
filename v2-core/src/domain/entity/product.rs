//! 販売カタログの共通商品マスターエンティティ（`HoneyProduct`）。
//!
//! 責務・不変条件（Invariants）:
//! - ユーザー所有（`owner_user_id`）のカタログ商品を表す。
//! - 商品名（`name_jp`）は必須、産地 3 階層（`origin_country` / `origin_region` / `origin_city`）や
//!   `honey_type` は `SingleLineText`（Trim + NFC・制御文字拒否）で統一する。
//! - フィールドは非公開とし、コンストラクタ（`new` / `from_persisted`）で `updated_at >= created_at` を強制する。

use crate::clock::JstDateTime;
use crate::domain::id::{BeekeeperId, FlowerId, ProductId, UserId};
use crate::domain::values::{BottleMemoBody, HoneyProductName, SingleLineText};
use crate::error::{DataIntegrityError, DomainValidationError};

/// `honey_products` および `honey_product_flowers` に対応する商品マスターエンティティ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyProduct {
    id: ProductId,
    owner_user_id: UserId,
    name_jp: HoneyProductName,
    name_en: Option<HoneyProductName>,
    beekeeper_id: Option<BeekeeperId>,
    honey_type: Option<SingleLineText>,
    origin_country: Option<SingleLineText>,
    origin_region: Option<SingleLineText>,
    origin_city: Option<SingleLineText>,
    flower_ids: Vec<FlowerId>,
    note: Option<BottleMemoBody>,
    created_at: JstDateTime,
    updated_at: JstDateTime,
}

impl HoneyProduct {
    /// 不変条件（`updated_at >= created_at`）を検証して新規 `HoneyProduct` を構築する。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: ProductId,
        owner_user_id: UserId,
        name_jp: HoneyProductName,
        name_en: Option<HoneyProductName>,
        beekeeper_id: Option<BeekeeperId>,
        honey_type: Option<SingleLineText>,
        origin_country: Option<SingleLineText>,
        origin_region: Option<SingleLineText>,
        origin_city: Option<SingleLineText>,
        flower_ids: Vec<FlowerId>,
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
            name_jp,
            name_en,
            beekeeper_id,
            honey_type,
            origin_country,
            origin_region,
            origin_city,
            flower_ids,
            note,
            created_at,
            updated_at,
        })
    }

    /// DB 保存値から `updated_at >= created_at` を検証して `HoneyProduct` を復元する。
    #[allow(clippy::too_many_arguments)]
    pub fn from_persisted(
        id: ProductId,
        owner_user_id: UserId,
        name_jp: HoneyProductName,
        name_en: Option<HoneyProductName>,
        beekeeper_id: Option<BeekeeperId>,
        honey_type: Option<SingleLineText>,
        origin_country: Option<SingleLineText>,
        origin_region: Option<SingleLineText>,
        origin_city: Option<SingleLineText>,
        flower_ids: Vec<FlowerId>,
        note: Option<BottleMemoBody>,
        created_at: JstDateTime,
        updated_at: JstDateTime,
    ) -> Result<Self, DataIntegrityError> {
        if updated_at < created_at {
            return Err(DataIntegrityError::new(
                "honey_products",
                "updated_at",
                "persisted updated_at cannot precede created_at",
            ));
        }

        Ok(Self {
            id,
            owner_user_id,
            name_jp,
            name_en,
            beekeeper_id,
            honey_type,
            origin_country,
            origin_region,
            origin_city,
            flower_ids,
            note,
            created_at,
            updated_at,
        })
    }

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

    /// 商品名と花構成を更新する（`now < self.updated_at` の時刻逆行を拒否）。
    pub fn update_catalog_info(
        &mut self,
        name_jp: HoneyProductName,
        flower_ids: Vec<FlowerId>,
        now: JstDateTime,
    ) -> Result<(), DomainValidationError> {
        if now < self.updated_at {
            return Err(DomainValidationError::new(
                "updated_at",
                "TIMESTAMP_REGRESSION",
                "updated_at must not move backward",
            ));
        }
        self.name_jp = name_jp;
        self.flower_ids = flower_ids;
        self.updated_at = now;
        Ok(())
    }

    pub const fn id(&self) -> ProductId {
        self.id
    }

    pub const fn owner_user_id(&self) -> UserId {
        self.owner_user_id
    }

    pub fn name_jp(&self) -> &HoneyProductName {
        &self.name_jp
    }

    pub fn name_en(&self) -> Option<&HoneyProductName> {
        self.name_en.as_ref()
    }

    pub const fn beekeeper_id(&self) -> Option<BeekeeperId> {
        self.beekeeper_id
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
    use super::HoneyProduct;
    use crate::clock::JstDateTime;
    use crate::domain::id::{ProductId, UserId};
    use crate::domain::values::{HoneyProductName, SingleLineText};

    /// HoneyProduct の所有者一致を許可し、他ユーザーからの操作を OWNERSHIP_MISMATCH で拒否すること
    #[test]
    fn enforces_product_ownership() {
        let now: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("valid ts");
        let owner: UserId = UserId::new(1).expect("owner");
        let other: UserId = UserId::new(2).expect("other");
        let product: HoneyProduct = HoneyProduct::new(
            ProductId::new(10).expect("product id"),
            owner,
            HoneyProductName::from_input("アカシア蜂蜜").expect("name"),
            None,
            None,
            None,
            Some(SingleLineText::from_input("origin_country", "日本").expect("country")),
            Some(SingleLineText::from_input("origin_region", "長野県").expect("region")),
            Some(SingleLineText::from_input("origin_city", "松本市").expect("city")),
            Vec::new(),
            None,
            now,
            now,
        )
        .expect("valid product");

        assert!(product.ensure_owned_by(owner).is_ok());
        assert_eq!(
            product.ensure_owned_by(other).expect_err("other rejected").code,
            "OWNERSHIP_MISMATCH"
        );
    }

    /// 同時刻の created_at == updated_at を許可し、updated_at < created_at を生成・復元とも拒否すること
    #[test]
    fn enforces_updated_at_not_before_created_at() {
        let t0: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).expect("t0");
        let t1: JstDateTime =
            JstDateTime::from_ymd_hms_millis(2026, 12, 12, 11, 0, 0, 0).expect("t1");
        let owner: UserId = UserId::new(1).expect("owner");
        let id: ProductId = ProductId::new(10).expect("id");
        let name: HoneyProductName = HoneyProductName::from_input("百花蜜").expect("name");

        assert!(HoneyProduct::new(
            id,
            owner,
            name.clone(),
            None,
            None,
            None,
            None,
            None,
            None,
            Vec::new(),
            None,
            t0,
            t0,
        )
        .is_ok());

        assert_eq!(
            HoneyProduct::new(
                id,
                owner,
                name.clone(),
                None,
                None,
                None,
                None,
                None,
                None,
                Vec::new(),
                None,
                t1,
                t0,
            )
            .expect_err("inverted timestamps must fail")
            .code,
            "TIMESTAMP_ORDER_INVALID"
        );

        assert!(HoneyProduct::from_persisted(
            id,
            owner,
            name,
            None,
            None,
            None,
            None,
            None,
            None,
            Vec::new(),
            None,
            t1,
            t0,
        )
        .is_err());
    }
}
