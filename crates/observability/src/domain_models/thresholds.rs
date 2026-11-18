use api_models::observability::alert_manager::thresholds as api;
use diesel_models::observability::alert_manager::thresholds as storage;
use error_stack::{report, ResultExt};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_manager::{AlertManagerError, AlertManagerResult};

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

fn validate_non_empty(field: &str, value: &str) -> AlertManagerResult<()> {
    if value.trim().is_empty() {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable(format!("{field} must not be empty"));
    }
    Ok(())
}

fn validate_key_and_actor(
    name: &str,
    product: &str,
    merchant_id: &str,
    updated_by: &str,
) -> AlertManagerResult<()> {
    validate_non_empty("name", name)?;
    validate_non_empty("product", product)?;
    validate_non_empty("merchant_id", merchant_id)?;
    validate_non_empty("updated_by", updated_by)
}

impl TryFrom<api::ThresholdUpsertRequest> for ThresholdOverride {
    type Error = error_stack::Report<AlertManagerError>;

    fn try_from(request: api::ThresholdUpsertRequest) -> Result<Self, Self::Error> {
        let merchant_id = request.merchant_id.trim().to_owned();
        validate_key_and_actor(
            &request.name,
            &request.product,
            &merchant_id,
            &request.updated_by,
        )?;
        let values = [
            request.min_volume,
            request.min_impacted_volume,
            request.tolerance,
            request.diff_threshold,
        ];
        if values.into_iter().flatten().any(|value| !value.is_finite()) {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("threshold values must be finite numbers or null");
        }
        Ok(Self {
            name: request.name,
            product: request.product,
            merchant_id,
            profile_id: request.profile_id.trim().to_owned(),
            min_volume: request.min_volume,
            min_impacted_volume: request.min_impacted_volume,
            tolerance: request.tolerance,
            diff_threshold: request.diff_threshold,
            updated_by: request.updated_by,
            last_updated_at: common_utils::date_time::now(),
            is_deleted: false,
        })
    }
}

impl TryFrom<api::ThresholdDeleteRequest> for ThresholdOverride {
    type Error = error_stack::Report<AlertManagerError>;

    fn try_from(request: api::ThresholdDeleteRequest) -> Result<Self, Self::Error> {
        let merchant_id = request.merchant_id.trim().to_owned();
        validate_key_and_actor(
            &request.name,
            &request.product,
            &merchant_id,
            &request.updated_by,
        )?;
        Ok(Self {
            name: request.name,
            product: request.product,
            merchant_id,
            profile_id: request.profile_id.trim().to_owned(),
            min_volume: None,
            min_impacted_volume: None,
            tolerance: None,
            diff_threshold: None,
            updated_by: request.updated_by,
            last_updated_at: common_utils::date_time::now(),
            is_deleted: true,
        })
    }
}

impl From<ThresholdOverride> for api::ThresholdResponse {
    fn from(threshold: ThresholdOverride) -> Self {
        Self {
            name: threshold.name,
            product: threshold.product,
            merchant_id: threshold.merchant_id,
            profile_id: threshold.profile_id,
            min_volume: threshold.min_volume,
            min_impacted_volume: threshold.min_impacted_volume,
            tolerance: threshold.tolerance,
            diff_threshold: threshold.diff_threshold,
            updated_by: threshold.updated_by,
            last_updated_at: threshold.last_updated_at,
            is_deleted: threshold.is_deleted,
        }
    }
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
