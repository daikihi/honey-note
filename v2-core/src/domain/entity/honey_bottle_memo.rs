//! ボトル用メモエンティティ（`HoneyBottleMemo`, 別 Entity 先行定義）。
//!
//! 不変条件（Invariants、設計仕様 §2.1・§2.3）:
//! - 本文（`body`）は空でない正規化済み複数行テキスト（`BottleMemoBody`）。
//! - フィールドは非公開とし、`Archived` 状態のボトルに対するメモ作成・更新および時刻逆行を拒否する。

use crate::clock::JstDateTime;
use crate::domain::entity::HoneyBottle;
use crate::domain::id::{BottleMemoId, HoneyBottleId, UserId};
use crate::domain::values::BottleMemoBody;
use crate::error::{DataIntegrityError, DomainValidationError};

/// `honey_bottle_memos` に対応するボトルメモエンティティ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyBottleMemo {
    id: BottleMemoId,
    honey_bottle_id: HoneyBottleId,
    owner_user_id: UserId,
    body: BottleMemoBody,
    created_at: JstDateTime,
    updated_at: JstDateTime,
}

impl HoneyBottleMemo {
    /// 対象 `HoneyBottle` の所有権と `Active` 状態を検証して新規メモを生成する。
    pub fn new_for_bottle(
        id: BottleMemoId,
        bottle: &HoneyBottle,
        actor: UserId,
        body: BottleMemoBody,
        now: JstDateTime,
    ) -> Result<Self, DomainValidationError> {
        bottle.ensure_owned_by(actor)?;
        bottle.ensure_editable()?;

        Ok(Self {
            id,
            honey_bottle_id: bottle.id(),
            owner_user_id: actor,
            body,
            created_at: now,
            updated_at: now,
        })
    }

    /// DB 保存値から `updated_at >= created_at` を検証して `HoneyBottleMemo` を復元する。
    pub fn from_persisted(
        id: BottleMemoId,
        honey_bottle_id: HoneyBottleId,
        owner_user_id: UserId,
        body: BottleMemoBody,
        created_at: JstDateTime,
        updated_at: JstDateTime,
    ) -> Result<Self, DataIntegrityError> {
        if updated_at < created_at {
            return Err(DataIntegrityError::new(
                "honey_bottle_memos",
                "updated_at",
                "persisted updated_at cannot precede created_at",
            ));
        }
        Ok(Self {
            id,
            honey_bottle_id,
            owner_user_id,
            body,
            created_at,
            updated_at,
        })
    }

    /// 対象ボトルが `Active` かつ一致していることを検証してメモ本文を更新する。
    pub fn update_body(
        &mut self,
        bottle: &HoneyBottle,
        actor: UserId,
        body: BottleMemoBody,
        now: JstDateTime,
    ) -> Result<(), DomainValidationError> {
        if bottle.id() != self.honey_bottle_id {
            return Err(DomainValidationError::new(
                "honey_bottle_id",
                "MEMO_BOTTLE_ID_MISMATCH",
                "memo does not belong to the specified honey bottle",
            ));
        }
        bottle.ensure_owned_by(actor)?;
        bottle.ensure_editable()?;
        if now < self.updated_at {
            return Err(DomainValidationError::new(
                "updated_at",
                "TIMESTAMP_REGRESSION",
                "updated_at must not move backward",
            ));
        }

        self.body = body;
        self.updated_at = now;
        Ok(())
    }

    pub const fn id(&self) -> BottleMemoId {
        self.id
    }

    pub const fn honey_bottle_id(&self) -> HoneyBottleId {
        self.honey_bottle_id
    }

    pub const fn owner_user_id(&self) -> UserId {
        self.owner_user_id
    }

    pub fn body(&self) -> &BottleMemoBody {
        &self.body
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
    use super::HoneyBottleMemo;
    use crate::clock::JstDateTime;
    use crate::domain::entity::{HoneyBottle, HoneyBottleProductSnapshot, PurchaseInfo};
    use crate::domain::id::{BottleMemoId, HoneyBottleId, ProductId, UserId, VariantId};
    use crate::domain::values::{BottleMemoBody, HoneyProductName, SerialNumber};

    /// Active ボトルではメモ作成・更新が可能で、Archived 後はメモ更新を拒否すること
    #[test]
    fn allows_memo_update_when_active_and_rejects_when_archived() {
        let t0: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).unwrap();
        let t1: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 11, 0, 0, 0).unwrap();
        let owner: UserId = UserId::new(1).unwrap();
        let bottle_id: HoneyBottleId = HoneyBottleId::new(1).unwrap();
        let snapshot: HoneyBottleProductSnapshot = HoneyBottleProductSnapshot::new(
            bottle_id,
            HoneyProductName::from_input("レンゲ蜂蜜").unwrap(),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Vec::new(),
            None,
            None,
            None,
            None,
            None,
            t0,
        );
        let mut bottle: HoneyBottle = HoneyBottle::new_active(
            bottle_id,
            owner,
            ProductId::new(1).unwrap(),
            VariantId::new(1).unwrap(),
            SerialNumber::new(1).unwrap(),
            PurchaseInfo::default(),
            snapshot,
            t0,
        )
        .unwrap();

        let mut memo: HoneyBottleMemo = HoneyBottleMemo::new_for_bottle(
            BottleMemoId::new(1).unwrap(),
            &bottle,
            owner,
            BottleMemoBody::from_input("開封メモ").unwrap(),
            t0,
        )
        .expect("create memo while active");

        memo.update_body(
            &bottle,
            owner,
            BottleMemoBody::from_input("半分消費").unwrap(),
            t1,
        )
        .expect("update memo while active");
        assert_eq!(memo.body().as_str(), "半分消費");

        bottle.archive(t1).unwrap();
        assert_eq!(
            memo.update_body(
                &bottle,
                owner,
                BottleMemoBody::from_input("Archive後更新").unwrap(),
                t1,
            )
            .expect_err("archived must reject memo update")
            .code,
            "ARCHIVED_BOTTLE_IMMUTABLE"
        );
    }
}
