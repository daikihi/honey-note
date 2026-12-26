//! `CreateProduct` 用正規化済みコマンド（`CreateProductCommand`）。
//!
//! 責務:
//! - 商品マスター作成に必要な全フィールドを検証済み Domain VO として保持する。
//! - `flower_ids` はコンストラクタ内で昇順ソート＋重複除去して正規化する。

use crate::domain::id::{BeekeeperId, FlowerId};
use crate::domain::values::{BottleMemoBody, HoneyProductName, SingleLineText};
use serde_json::{json, Value};

/// `honey_products` 新規作成の正規化済みコマンド。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateProductCommand {
    name_jp: HoneyProductName,
    name_en: Option<HoneyProductName>,
    beekeeper_id: Option<BeekeeperId>,
    honey_type: Option<SingleLineText>,
    origin_country: Option<SingleLineText>,
    origin_region: Option<SingleLineText>,
    origin_city: Option<SingleLineText>,
    flower_ids: Vec<FlowerId>,
    note: Option<BottleMemoBody>,
}

impl CreateProductCommand {
    /// 検証済み VO から `CreateProductCommand` を構築する（`flower_ids` は昇順・重複除去）。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name_jp: HoneyProductName,
        name_en: Option<HoneyProductName>,
        beekeeper_id: Option<BeekeeperId>,
        honey_type: Option<SingleLineText>,
        origin_country: Option<SingleLineText>,
        origin_region: Option<SingleLineText>,
        origin_city: Option<SingleLineText>,
        mut flower_ids: Vec<FlowerId>,
        note: Option<BottleMemoBody>,
    ) -> Self {
        flower_ids.sort_by_key(|id: &FlowerId| id.as_i64());
        flower_ids.dedup();
        Self {
            name_jp,
            name_en,
            beekeeper_id,
            honey_type,
            origin_country,
            origin_region,
            origin_city,
            flower_ids,
            note,
        }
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

    /// 3B 監査ログ（`operation.accepted`）向けの正規化済み JSON 表現を返す。
    pub fn to_normalized_json(&self) -> Value {
        let flower_id_values: Vec<i64> = self.flower_ids.iter().map(|id| id.as_i64()).collect();
        json!({
            "operation": "CreateProduct",
            "name_jp": self.name_jp.as_str(),
            "name_en": self.name_en.as_ref().map(HoneyProductName::as_str),
            "beekeeper_id": self.beekeeper_id.map(BeekeeperId::as_i64),
            "honey_type": self.honey_type.as_ref().map(SingleLineText::as_str),
            "origin_country": self.origin_country.as_ref().map(SingleLineText::as_str),
            "origin_region": self.origin_region.as_ref().map(SingleLineText::as_str),
            "origin_city": self.origin_city.as_ref().map(SingleLineText::as_str),
            "flower_ids": flower_id_values,
            "note": self.note.as_ref().map(BottleMemoBody::as_str),
        })
    }
}
