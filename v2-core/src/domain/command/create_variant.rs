//! `CreateVariant` 用正規化済みコマンド（`CreateVariantCommand`）。

use crate::domain::id::ProductId;
use crate::domain::values::{BottleMemoBody, HarvestYear, PositiveGrams, VariantLabel};
use serde_json::{json, Value};

/// `honey_product_variants` 新規作成の正規化済みコマンド。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateVariantCommand {
    product_id: ProductId,
    variant_label: Option<VariantLabel>,
    harvest_year: Option<HarvestYear>,
    volume_grams: Option<PositiveGrams>,
    note: Option<BottleMemoBody>,
}

impl CreateVariantCommand {
    /// 検証済み VO から `CreateVariantCommand` を構築する。
    pub fn new(
        product_id: ProductId,
        variant_label: Option<VariantLabel>,
        harvest_year: Option<HarvestYear>,
        volume_grams: Option<PositiveGrams>,
        note: Option<BottleMemoBody>,
    ) -> Self {
        Self {
            product_id,
            variant_label,
            harvest_year,
            volume_grams,
            note,
        }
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

    /// 3B 監査ログ（`operation.accepted`）向けの正規化済み JSON 表現を返す。
    pub fn to_normalized_json(&self) -> Value {
        json!({
            "operation": "CreateVariant",
            "product_id": self.product_id.as_i64(),
            "variant_label": self.variant_label.as_ref().map(VariantLabel::as_str),
            "harvest_year": self.harvest_year.map(HarvestYear::as_u16),
            "volume_grams": self.volume_grams.map(PositiveGrams::as_u32),
            "note": self.note.as_ref().map(BottleMemoBody::as_str),
        })
    }
}
