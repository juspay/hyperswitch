use std::collections::BTreeMap;

use api_models::observability::alert_occurrence as api;
use common_enums::observability::alert_rules::Severity;
use common_types::observability::alert_occurrence::{AlertOccurrenceData, AlertOccurrenceDataV1};
use diesel_models::observability::alert_occurrence as storage;
use time::PrimitiveDateTime;

use super::{alert_label::AlertLabel, alert_rules::StoredAlertRule, behaviour::Conversion};
use crate::domain::metrics::Breach;

pub const ALERT_OCCURRENCE_LIST_DEFAULT_LIMIT: u16 = 10;
pub const ALERT_OCCURRENCE_LIST_MAX_LIMIT: u16 = 100;

const OCCURRENCE_ID_PREFIX: &str = "occ";
pub const SEVERITY_LABEL: &str = "severity";
pub const REASON_LABEL: &str = "reason";

#[derive(Clone, Debug, PartialEq)]
pub struct AlertOccurrence {
    pub id: String,
    pub rule_id: String,
    pub severity: Severity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

impl Conversion for AlertOccurrence {
    type DstType = storage::AlertOccurrence;
    type NewDstType = storage::AlertOccurrenceNew;

    fn convert(self) -> Self::DstType {
        storage::AlertOccurrence {
            id: self.id,
            rule_id: self.rule_id,
            severity: self.severity,
            occurrence_data: self.occurrence_data,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertOccurrenceNew {
            id: self.id,
            rule_id: self.rule_id,
            severity: self.severity,
            occurrence_data: self.occurrence_data,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            id: item.id,
            rule_id: item.rule_id,
            severity: item.severity,
            occurrence_data: item.occurrence_data,
            created_at: item.created_at,
            last_modified_at: item.last_modified_at,
        }
    }
}

impl AlertOccurrence {
    pub fn from_breach(rule: &StoredAlertRule, breach: &Breach, now: PrimitiveDateTime) -> Self {
        Self {
            id: common_utils::generate_time_ordered_id(OCCURRENCE_ID_PREFIX),
            rule_id: rule.id.clone(),
            severity: breach.severity,
            occurrence_data: AlertOccurrenceData::V1(AlertOccurrenceDataV1 {
                reason: breach.reason,
                current: breach.current,
                threshold: breach.threshold,
                description: breach.description.clone(),
            }),
            created_at: now,
            last_modified_at: now,
        }
    }

    pub fn construct_labels_with_defaults(
        &self,
        mut series_labels: BTreeMap<String, String>,
    ) -> Vec<AlertLabel> {
        let AlertOccurrenceData::V1(data) = &self.occurrence_data;
        series_labels.insert(SEVERITY_LABEL.to_owned(), self.severity.to_string());
        series_labels.insert(REASON_LABEL.to_owned(), data.reason.to_string());
        series_labels
            .into_iter()
            .map(|(key, value)| AlertLabel {
                occurrence_id: self.id.clone(),
                rule_id: self.rule_id.clone(),
                key,
                value,
                created_at: self.created_at,
            })
            .collect()
    }
}

impl From<AlertOccurrence> for api::AlertOccurrenceResponse {
    fn from(occurrence: AlertOccurrence) -> Self {
        Self {
            id: occurrence.id,
            rule_id: occurrence.rule_id,
            severity: occurrence.severity,
            occurrence_data: occurrence.occurrence_data,
            created_at: occurrence.created_at,
            last_modified_at: occurrence.last_modified_at,
        }
    }
}
