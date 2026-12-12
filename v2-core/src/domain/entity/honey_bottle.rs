//! 物理的な蜂蜜ボトル 1 本を表す集約ルート（`HoneyBottle`）および状態遷移。
//!
//! 不変条件（Invariants、設計仕様 §2.2・§2.3・§4）:
//! - 状態は `Active`（`archived_at == None`）と `Archived`（`archived_at == Some(_)`）の 2 状態のみ。
//! - 集約内部フィールドはすべて非公開とし、検証付きメソッド以外からの直接書き換え（`Archived` 制約迂回等）を
//!   コンパイル時に禁止する。
//! - `archive` / `restore` は冪等であり、既に目標状態にある場合は `StateTransitionOutcome::Unchanged` を返し、
//!   `archived_at` および `updated_at` を一切変更しない（CommitSeq も進めない）。
//! - `created_at` は不変であり、`updated_at` は逆行しない（`now < self.updated_at` を拒否）。

use crate::clock::JstDateTime;
use crate::domain::entity::HoneyBottleProductSnapshot;
use crate::domain::id::{HoneyBottleId, ProductId, UserId, VariantId};
use crate::domain::values::{PurchaseDate, PurchasePlace, SerialNumber, UserManagementNumber};
use crate::error::{DataIntegrityError, DomainValidationError};
use serde::{Deserialize, Serialize};

/// 物理ボトルのライフサイクル状態（2 状態のみ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BottleStatus {
    Active,
    Archived,
}

/// 状態遷移操作の結果（変更あり / 無変更冪等）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateTransitionOutcome {
    /// 状態が実際に変化し、永続化（CommitSeq 採番）が必要。
    Changed,
    /// 既に目標状態であり無変更（`updated_at`・`CommitSeq` を進めない）。
    Unchanged,
}

/// ボトルに紐づく購入情報（日付のみ・購入場所、いずれも任意）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurchaseInfo {
    pub purchased_on: Option<PurchaseDate>,
    pub purchase_place: Option<PurchasePlace>,
}

/// 物理的な蜂蜜ボトル 1 本を表す集約ルート（`honey_bottles` + 1:1 `product_snapshot`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoneyBottle {
    id: HoneyBottleId,
    owner_user_id: UserId,
    product_id: ProductId,
    variant_id: VariantId,
    serial_number: SerialNumber,
    user_management_number: Option<UserManagementNumber>,
    purchase: PurchaseInfo,
    archived_at: Option<JstDateTime>,
    created_at: JstDateTime,
    updated_at: JstDateTime,
    product_snapshot: HoneyBottleProductSnapshot,
}

impl HoneyBottle {
    /// 新規ボトルを構築する（初期状態は `Active`、`user_management_number` は `None`）。
    #[allow(clippy::too_many_arguments)]
    pub fn new_active(
        id: HoneyBottleId,
        owner_user_id: UserId,
        product_id: ProductId,
        variant_id: VariantId,
        serial_number: SerialNumber,
        purchase: PurchaseInfo,
        product_snapshot: HoneyBottleProductSnapshot,
        now: JstDateTime,
    ) -> Result<Self, DomainValidationError> {
        if product_snapshot.honey_bottle_id() != id {
            return Err(DomainValidationError::new(
                "product_snapshot",
                "SNAPSHOT_BOTTLE_ID_MISMATCH",
                "product_snapshot.honey_bottle_id must match honey_bottle.id",
            ));
        }

        Ok(Self {
            id,
            owner_user_id,
            product_id,
            variant_id,
            serial_number,
            user_management_number: None,
            purchase,
            archived_at: None,
            created_at: now,
            updated_at: now,
            product_snapshot,
        })
    }

    /// DB 保存値から不変条件（Snapshot ID 一致・時刻順序）を検証して `HoneyBottle` を復元する。
    #[allow(clippy::too_many_arguments)]
    pub fn from_persisted(
        id: HoneyBottleId,
        owner_user_id: UserId,
        product_id: ProductId,
        variant_id: VariantId,
        serial_number: SerialNumber,
        user_management_number: Option<UserManagementNumber>,
        purchase: PurchaseInfo,
        archived_at: Option<JstDateTime>,
        created_at: JstDateTime,
        updated_at: JstDateTime,
        product_snapshot: HoneyBottleProductSnapshot,
    ) -> Result<Self, DataIntegrityError> {
        if product_snapshot.honey_bottle_id() != id {
            return Err(DataIntegrityError::new(
                "honey_bottle_product_snapshots",
                "honey_bottle_id",
                "persisted snapshot honey_bottle_id does not match honey_bottles.id",
            ));
        }
        if updated_at < created_at {
            return Err(DataIntegrityError::new(
                "honey_bottles",
                "updated_at",
                "persisted updated_at cannot precede created_at",
            ));
        }
        if let Some(archived) = archived_at {
            if archived < created_at || updated_at < archived {
                return Err(DataIntegrityError::new(
                    "honey_bottles",
                    "archived_at",
                    "persisted archived_at must lie within created_at..=updated_at",
                ));
            }
        }

        Ok(Self {
            id,
            owner_user_id,
            product_id,
            variant_id,
            serial_number,
            user_management_number,
            purchase,
            archived_at,
            created_at,
            updated_at,
            product_snapshot,
        })
    }

    /// 現在のライフサイクル状態（`Active` / `Archived`）を返す。
    pub const fn status(&self) -> BottleStatus {
        match self.archived_at {
            None => BottleStatus::Active,
            Some(_) => BottleStatus::Archived,
        }
    }

    /// システム表示管理番号（`U{UserId}-{最低6桁}`）を返す。
    pub fn display_management_number(&self) -> String {
        self.serial_number.format_display(self.owner_user_id)
    }

    /// 指定ユーザーが本ボトルの所有者であることを検証する。
    pub fn ensure_owned_by(&self, actor: UserId) -> Result<(), DomainValidationError> {
        if self.owner_user_id != actor {
            return Err(DomainValidationError::new(
                "owner_user_id",
                "OWNERSHIP_MISMATCH",
                "actor does not own this honey bottle",
            ));
        }
        Ok(())
    }

    /// ボトルが編集・観察追加・メモ更新可能な `Active` 状態であることを検証する。
    pub fn ensure_editable(&self) -> Result<(), DomainValidationError> {
        if self.status() == BottleStatus::Archived {
            return Err(DomainValidationError::new(
                "archived_at",
                "ARCHIVED_BOTTLE_IMMUTABLE",
                "archived honey bottle cannot be edited or receive observations/memos",
            ));
        }
        Ok(())
    }

    /// ボトルを `Archived` へ遷移する（既に `Archived` の場合は無変更冪等で `updated_at` 不変）。
    pub fn archive(
        &mut self,
        now: JstDateTime,
    ) -> Result<StateTransitionOutcome, DomainValidationError> {
        if self.status() == BottleStatus::Archived {
            return Ok(StateTransitionOutcome::Unchanged);
        }
        self.ensure_non_regressing_timestamp(now)?;
        self.archived_at = Some(now);
        self.updated_at = now;
        Ok(StateTransitionOutcome::Changed)
    }

    /// ボトルを `Active` へ復元する（既に `Active` の場合は無変更冪等で `updated_at` 不変）。
    pub fn restore(
        &mut self,
        now: JstDateTime,
    ) -> Result<StateTransitionOutcome, DomainValidationError> {
        if self.status() == BottleStatus::Active {
            return Ok(StateTransitionOutcome::Unchanged);
        }
        self.ensure_non_regressing_timestamp(now)?;
        self.archived_at = None;
        self.updated_at = now;
        Ok(StateTransitionOutcome::Changed)
    }

    /// ユーザー任意管理番号を更新する（`Archived` 状態では拒否）。
    pub fn update_user_management_number(
        &mut self,
        user_management_number: Option<UserManagementNumber>,
        now: JstDateTime,
    ) -> Result<(), DomainValidationError> {
        self.ensure_editable()?;
        self.ensure_non_regressing_timestamp(now)?;
        self.user_management_number = user_management_number;
        self.updated_at = now;
        Ok(())
    }

    /// 購入情報を更新する（`Archived` 状態では拒否）。
    pub fn update_purchase_info(
        &mut self,
        purchase: PurchaseInfo,
        now: JstDateTime,
    ) -> Result<(), DomainValidationError> {
        self.ensure_editable()?;
        self.ensure_non_regressing_timestamp(now)?;
        self.purchase = purchase;
        self.updated_at = now;
        Ok(())
    }

    /// ボトル独立の商品スナップショットを更新する（`Archived` 状態・ID 不一致では拒否）。
    pub fn update_product_snapshot(
        &mut self,
        mut snapshot: HoneyBottleProductSnapshot,
        now: JstDateTime,
    ) -> Result<(), DomainValidationError> {
        self.ensure_editable()?;
        if snapshot.honey_bottle_id() != self.id {
            return Err(DomainValidationError::new(
                "product_snapshot",
                "SNAPSHOT_BOTTLE_ID_MISMATCH",
                "product_snapshot.honey_bottle_id must match honey_bottle.id",
            ));
        }
        self.ensure_non_regressing_timestamp(now)?;
        snapshot.set_updated_at(now);
        self.product_snapshot = snapshot;
        self.updated_at = now;
        Ok(())
    }

    pub const fn id(&self) -> HoneyBottleId {
        self.id
    }

    pub const fn owner_user_id(&self) -> UserId {
        self.owner_user_id
    }

    pub const fn product_id(&self) -> ProductId {
        self.product_id
    }

    pub const fn variant_id(&self) -> VariantId {
        self.variant_id
    }

    pub const fn serial_number(&self) -> SerialNumber {
        self.serial_number
    }

    pub fn user_management_number(&self) -> Option<&UserManagementNumber> {
        self.user_management_number.as_ref()
    }

    pub fn purchase(&self) -> &PurchaseInfo {
        &self.purchase
    }

    pub const fn archived_at(&self) -> Option<JstDateTime> {
        self.archived_at
    }

    pub const fn created_at(&self) -> JstDateTime {
        self.created_at
    }

    pub const fn updated_at(&self) -> JstDateTime {
        self.updated_at
    }

    /// 読取専用の `HoneyBottleProductSnapshot` 参照を返す（直接書き換え不可）。
    pub fn product_snapshot(&self) -> &HoneyBottleProductSnapshot {
        &self.product_snapshot
    }

    fn ensure_non_regressing_timestamp(&self, now: JstDateTime) -> Result<(), DomainValidationError> {
        if now < self.updated_at {
            return Err(DomainValidationError::new(
                "updated_at",
                "TIMESTAMP_REGRESSION",
                "updated_at must not move backward",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{BottleStatus, HoneyBottle, PurchaseInfo, StateTransitionOutcome};
    use crate::clock::JstDateTime;
    use crate::domain::entity::HoneyBottleProductSnapshot;
    use crate::domain::id::{HoneyBottleId, ProductId, UserId, VariantId};
    use crate::domain::values::{
        HoneyProductName, PurchaseDate, PurchasePlace, SerialNumber, UserManagementNumber,
    };

    fn sample_bottle(now: JstDateTime) -> HoneyBottle {
        let bottle_id: HoneyBottleId = HoneyBottleId::new(1).expect("bottle id");
        let snapshot: HoneyBottleProductSnapshot = HoneyBottleProductSnapshot::new(
            bottle_id,
            HoneyProductName::from_input("アカシア蜂蜜").expect("name"),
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
            now,
        );
        HoneyBottle::new_active(
            bottle_id,
            UserId::new(42).expect("user"),
            ProductId::new(10).expect("product"),
            VariantId::new(20).expect("variant"),
            SerialNumber::new(125).expect("serial"),
            PurchaseInfo::default(),
            snapshot,
            now,
        )
        .expect("new active bottle")
    }

    /// Active/Archived の双方向遷移・無変更冪等時の時刻不変・Archived 中の編集拒否を検証すること
    #[test]
    fn transitions_between_active_and_archived_with_idempotent_no_change() {
        let t0: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).unwrap();
        let t1: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 11, 0, 0, 0).unwrap();
        let t2: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 12, 0, 0, 0).unwrap();
        let t3: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 13, 0, 0, 0).unwrap();

        let mut bottle: HoneyBottle = sample_bottle(t0);
        assert_eq!(bottle.status(), BottleStatus::Active);
        assert_eq!(bottle.display_management_number(), "U42-000125");

        // Active に対する Restore は無変更冪等（updated_at 進まない）。
        assert_eq!(
            bottle.restore(t1).expect("idempotent restore"),
            StateTransitionOutcome::Unchanged
        );
        assert_eq!(bottle.updated_at(), t0);

        // Active -> Archived
        assert_eq!(
            bottle.archive(t1).expect("archive"),
            StateTransitionOutcome::Changed
        );
        assert_eq!(bottle.status(), BottleStatus::Archived);
        assert_eq!(bottle.archived_at(), Some(t1));
        assert_eq!(bottle.updated_at(), t1);

        // Archived に対する再 Archive は無変更冪等（archived_at・updated_at 不変）。
        assert_eq!(
            bottle.archive(t2).expect("idempotent archive"),
            StateTransitionOutcome::Unchanged
        );
        assert_eq!(bottle.archived_at(), Some(t1));
        assert_eq!(bottle.updated_at(), t1);

        // Archived 中の編集はすべて拒否。
        let mgmt: UserManagementNumber = UserManagementNumber::from_input("M-01").unwrap();
        assert_eq!(
            bottle
                .update_user_management_number(Some(mgmt.clone()), t2)
                .expect_err("archived edit must fail")
                .code,
            "ARCHIVED_BOTTLE_IMMUTABLE"
        );
        let edited_snapshot: HoneyBottleProductSnapshot = bottle
            .product_snapshot()
            .with_name_and_flowers(
                HoneyProductName::from_input("改名試行").unwrap(),
                Vec::new(),
            );
        assert_eq!(
            bottle
                .update_product_snapshot(edited_snapshot, t2)
                .expect_err("archived snapshot update must fail")
                .code,
            "ARCHIVED_BOTTLE_IMMUTABLE"
        );
        assert!(bottle
            .update_purchase_info(
                PurchaseInfo {
                    purchased_on: Some(PurchaseDate::from_input_str("2026-12-01").unwrap()),
                    purchase_place: Some(PurchasePlace::from_input("道の駅").unwrap()),
                },
                t2
            )
            .is_err());

        // Archived -> Active (Restore)
        assert_eq!(
            bottle.restore(t2).expect("restore"),
            StateTransitionOutcome::Changed
        );
        assert_eq!(bottle.status(), BottleStatus::Active);
        assert_eq!(bottle.archived_at(), None);
        assert_eq!(bottle.updated_at(), t2);

        // Restore 後は編集可能。
        bottle
            .update_user_management_number(Some(mgmt), t3)
            .expect("editable after restore");
        assert_eq!(bottle.updated_at(), t3);
        assert_eq!(bottle.created_at(), t0);
    }

    /// updated_at が現在値より過去へ逆行する更新を TIMESTAMP_REGRESSION で拒否すること
    #[test]
    fn rejects_timestamp_regression() {
        let t1: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 11, 0, 0, 0).unwrap();
        let t0: JstDateTime = JstDateTime::from_ymd_hms_millis(2026, 12, 12, 10, 0, 0, 0).unwrap();
        let mut bottle: HoneyBottle = sample_bottle(t1);
        assert_eq!(
            bottle.archive(t0).expect_err("regression must fail").code,
            "TIMESTAMP_REGRESSION"
        );
    }
}
