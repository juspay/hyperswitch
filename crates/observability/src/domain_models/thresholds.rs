use diesel_models::observability::alert_manager::thresholds as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

#[derive(Clone, Debug)]
pub struct ThresholdOverride {
    pub name: String,
    pub product: String,
    pub merchant_id: String,
    pub profile_id: String,
    pub min_volume: Option<f64>,
    pub min_impacted_volume: Option<f64>,
    pub tolerance: Option<f64>,
    pub diff_threshold: Option<f64>,
    pub updated_by: String,
    pub last_updated_at: PrimitiveDateTime,
    pub is_deleted: bool,
}

impl Conversion for ThresholdOverride {
    type DstType = storage::ThresholdOverride;
    type NewDstType = storage::ThresholdOverrideNew;

    fn convert(self) -> Self::DstType {
        storage::ThresholdOverride {
            name: self.name,
            product: self.product,
            merchant_id: self.merchant_id,
            profile_id: self.profile_id,
            min_volume: self.min_volume,
            min_impacted_volume: self.min_impacted_volume,
            tolerance: self.tolerance,
            diff_threshold: self.diff_threshold,
            updated_by: self.updated_by,
            last_updated_at: self.last_updated_at,
            is_deleted: self.is_deleted,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::ThresholdOverrideNew {
            name: self.name,
            product: self.product,
            merchant_id: self.merchant_id,
            profile_id: self.profile_id,
            min_volume: self.min_volume,
            min_impacted_volume: self.min_impacted_volume,
            tolerance: self.tolerance,
            diff_threshold: self.diff_threshold,
            updated_by: self.updated_by,
            is_deleted: self.is_deleted,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            name: item.name,
            product: item.product,
            merchant_id: item.merchant_id,
            profile_id: item.profile_id,
            min_volume: item.min_volume,
            min_impacted_volume: item.min_impacted_volume,
            tolerance: item.tolerance,
            diff_threshold: item.diff_threshold,
            updated_by: item.updated_by,
            last_updated_at: item.last_updated_at,
            is_deleted: item.is_deleted,
        }
    }
}

#[derive(Debug)]
pub enum ThresholdUpsertOutcome {
    Stored(ThresholdOverride),
    ActiveRuleLimitReached,
}

impl From<storage::ThresholdUpsertOutcome> for ThresholdUpsertOutcome {
    fn from(outcome: storage::ThresholdUpsertOutcome) -> Self {
        match outcome {
            storage::ThresholdUpsertOutcome::Stored(row) => {
                Self::Stored(ThresholdOverride::convert_back(row))
            }
            storage::ThresholdUpsertOutcome::ActiveRuleLimitReached => Self::ActiveRuleLimitReached,
        }
    }
}
