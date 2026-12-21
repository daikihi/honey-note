//! ドメイン値オブジェクト（`domain::values`）モジュールの公開エントリポイント。
//!
//! 責務:
//! - モジュール宣言と再エクスポートのみを行う（実装本体は 1 値オブジェクト = 1 ファイルで配置）。

pub mod acidity;
pub mod aroma_intensity;
pub mod bottle_memo_body;
pub mod crystal_texture;
pub mod crystallization_level;
pub mod display_name;
pub mod finish;
pub mod harvest_year;
pub mod honey_product_name;
pub mod mouthfeel;
pub mod observation_preference;
pub mod positive_grams;
pub mod purchase_date;
pub mod purchase_place;
pub mod serial_number;
pub mod single_line_text;
pub mod sweetness_intensity;
pub mod text;
pub mod user_management_number;
pub mod variant_label;

pub use acidity::Acidity;
pub use aroma_intensity::AromaIntensity;
pub use bottle_memo_body::BottleMemoBody;
pub use crystal_texture::CrystalTexture;
pub use crystallization_level::CrystallizationLevel;
pub use display_name::{DisplayName, DISPLAY_NAME_MAX_SCALARS};
pub use finish::Finish;
pub use harvest_year::{HarvestYear, HARVEST_YEAR_MAX, HARVEST_YEAR_MIN};
pub use honey_product_name::{HoneyProductName, HONEY_PRODUCT_NAME_MAX_SCALARS};
pub use mouthfeel::Mouthfeel;
pub use observation_preference::ObservationPreference;
pub use positive_grams::PositiveGrams;
pub use purchase_date::PurchaseDate;
pub use purchase_place::{PurchasePlace, PURCHASE_PLACE_MAX_SCALARS};
pub use serial_number::SerialNumber;
pub use single_line_text::{SingleLineText, SINGLE_LINE_TEXT_MAX_SCALARS};
pub use sweetness_intensity::SweetnessIntensity;
pub use text::{
    normalize_multiline_text, normalize_single_line_text, validate_persisted_multiline_text,
    validate_persisted_single_line_text, DEFAULT_MULTILINE_MAX_SCALARS,
};
pub use user_management_number::{UserManagementNumber, USER_MANAGEMENT_NUMBER_MAX_SCALARS};
pub use variant_label::{VariantLabel, VARIANT_LABEL_MAX_SCALARS};
