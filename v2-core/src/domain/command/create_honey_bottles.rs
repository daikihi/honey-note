//! `CreateHoneyBottles` 用正規化済みコマンド（`CreateHoneyBottlesCommand`）。
//!
//! 責務・不変条件:
//! - `quantity` は `NonZeroU32` で保持し、0 本作成を型レベルで表現不能にする（業務契約）。
//!   ※HTTP API 固有の上限（`quantity <= 10`）は Presentation 層（`RequestAdapter`）の責務。
//! - Canonical Fingerprint（v1）は固定フィールド順の正規化構造体から算出し、
//!   Product マスターの内容自体は含めない（Phase 0 §13.3）。

use crate::domain::command::fingerprint::CommandFingerprint;
use crate::domain::entity::PurchaseInfo;
use crate::domain::id::{RequestId, VariantId};
use crate::domain::values::PurchasePlace;
use crate::error::CoreError;
use serde::Serialize;
use serde_json::{json, Value};
use std::num::NonZeroU32;

/// `CreateHoneyBottles` ユースケースの正規化済みコマンド。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateHoneyBottlesCommand {
    request_id: RequestId,
    variant_id: VariantId,
    quantity: NonZeroU32,
    purchase: PurchaseInfo,
}

/// Canonical Fingerprint 算出専用の固定フィールド順シリアライズ構造体。
#[derive(Serialize)]
struct CanonicalCreateHoneyBottlesPayload<'a> {
    operation: &'static str,
    variant_id: i64,
    quantity: u32,
    purchased_on: Option<String>,
    purchase_place: Option<&'a str>,
}

impl CreateHoneyBottlesCommand {
    /// 検証済み ID・`NonZeroU32`・VO から `CreateHoneyBottlesCommand` を構築する。
    pub fn new(
        request_id: RequestId,
        variant_id: VariantId,
        quantity: NonZeroU32,
        purchase: PurchaseInfo,
    ) -> Self {
        Self {
            request_id,
            variant_id,
            quantity,
            purchase,
        }
    }

    pub const fn request_id(&self) -> RequestId {
        self.request_id
    }

    pub const fn variant_id(&self) -> VariantId {
        self.variant_id
    }

    pub const fn quantity(&self) -> NonZeroU32 {
        self.quantity
    }

    pub fn purchase(&self) -> &PurchaseInfo {
        &self.purchase
    }

    /// 冪等性検証用の Canonical Fingerprint（v1）を算出する。
    pub fn canonical_fingerprint_v1(&self) -> Result<CommandFingerprint, CoreError> {
        let canonical: CanonicalCreateHoneyBottlesPayload<'_> =
            CanonicalCreateHoneyBottlesPayload {
                operation: "CreateHoneyBottles",
                variant_id: self.variant_id.as_i64(),
                quantity: self.quantity.get(),
                purchased_on: self
                    .purchase
                    .purchased_on
                    .map(|date| date.to_yyyy_mm_dd()),
                purchase_place: self
                    .purchase
                    .purchase_place
                    .as_ref()
                    .map(PurchasePlace::as_str),
            };
        CommandFingerprint::compute_v1(&canonical)
    }

    /// 3B 監査ログ（`operation.accepted`）向けの正規化済み JSON 表現を返す。
    pub fn to_normalized_json(&self) -> Value {
        json!({
            "operation": "CreateHoneyBottles",
            "request_id": self.request_id.to_string(),
            "variant_id": self.variant_id.as_i64(),
            "quantity": self.quantity.get(),
            "purchased_on": self.purchase.purchased_on.map(|date| date.to_yyyy_mm_dd()),
            "purchase_place": self.purchase.purchase_place.as_ref().map(PurchasePlace::as_str),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::CreateHoneyBottlesCommand;
    use crate::domain::command::CommandFingerprint;
    use crate::domain::entity::PurchaseInfo;
    use crate::domain::id::{RequestId, VariantId};
    use crate::domain::values::{PurchaseDate, PurchasePlace};
    use std::num::NonZeroU32;

    /// 正規化後の入力値が同一（前後空白・NFD 差異を吸収後）であれば同一の Fingerprint を生成すること
    #[test]
    fn produces_identical_fingerprint_for_equivalent_normalized_commands() {
        let req_id: RequestId =
            RequestId::parse_str("550e8400-e29b-41d4-a716-446655440000").expect("uuid v4");
        let variant_id: VariantId = VariantId::new(10).expect("variant id");
        let qty: NonZeroU32 = NonZeroU32::new(2).expect("non-zero");

        let cmd_a: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
            req_id,
            variant_id,
            qty,
            PurchaseInfo {
                purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
                purchase_place: Some(PurchasePlace::from_input("  松本道の駅  ").expect("place")),
            },
        );
        // NFD（か + 結合濁点）と前後空白違いで同一正規化値になる入力
        let cmd_b: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
            req_id,
            variant_id,
            qty,
            PurchaseInfo {
                purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
                purchase_place: Some(PurchasePlace::from_input("松本道の駅").expect("place")),
            },
        );
        let cmd_diff_qty: CreateHoneyBottlesCommand = CreateHoneyBottlesCommand::new(
            req_id,
            variant_id,
            NonZeroU32::new(3).expect("non-zero"),
            PurchaseInfo {
                purchased_on: Some(PurchaseDate::from_input_str("2026-12-20").expect("date")),
                purchase_place: Some(PurchasePlace::from_input("松本道の駅").expect("place")),
            },
        );

        let fp_a: CommandFingerprint = cmd_a.canonical_fingerprint_v1().expect("fp a");
        let fp_b: CommandFingerprint = cmd_b.canonical_fingerprint_v1().expect("fp b");
        let fp_diff: CommandFingerprint = cmd_diff_qty.canonical_fingerprint_v1().expect("fp diff");

        assert_eq!(fp_a, fp_b);
        assert_ne!(fp_a, fp_diff);
    }
}
