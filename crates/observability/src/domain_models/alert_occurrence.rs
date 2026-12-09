use api_models::observability::alert_occurrence as api;
use diesel_models::observability::alert_occurrence as storage;
use error_stack::{Report, ResultExt};
pub use storage::{
    AlertOccurrenceCursor, AlertOccurrenceData, AlertOccurrenceDataV1, AlertOccurrenceSeverity,
    CursorDirection,
};
use time::PrimitiveDateTime;

use crate::errors::ObservabilityError;

#[derive(Clone, Debug, PartialEq)]
pub struct AlertOccurrence {
    pub id: String,
    pub rule_id: String,
    pub severity: AlertOccurrenceSeverity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

impl From<AlertOccurrence> for storage::AlertOccurrenceNew {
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

impl From<storage::AlertOccurrence> for AlertOccurrence {
    fn from(row: storage::AlertOccurrence) -> Self {
        Self {
            id: row.id,
            rule_id: row.rule_id,
            severity: row.severity,
            occurrence_data: row.occurrence_data,
            created_at: row.created_at,
            last_modified_at: row.last_modified_at,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AlertOccurrencePage {
    pub occurrences: Vec<AlertOccurrence>,
    pub has_more: bool,
}

impl From<storage::AlertOccurrencePage> for AlertOccurrencePage {
    fn from(page: storage::AlertOccurrencePage) -> Self {
        Self {
            occurrences: page
                .occurrences
                .into_iter()
                .map(AlertOccurrence::from)
                .collect(),
            has_more: page.has_more,
        }
    }
}

impl TryFrom<AlertOccurrence> for api::AlertOccurrenceResponse {
    type Error = Report<ObservabilityError>;

    fn try_from(occurrence: AlertOccurrence) -> Result<Self, Self::Error> {
        Ok(Self {
            occurrence_data: serde_json::to_value(&occurrence.occurrence_data)
                .change_context(ObservabilityError::InternalServerError)?,
            id: occurrence.id,
            rule_id: occurrence.rule_id,
            severity: occurrence.severity,
            created_at: occurrence.created_at,
            last_modified_at: occurrence.last_modified_at,
        })
    }
}

impl From<&AlertOccurrence> for api::AlertOccurrenceCursor {
    fn from(occurrence: &AlertOccurrence) -> Self {
        Self {
            created_at: occurrence.created_at,
            id: occurrence.id.clone(),
        }
    }
}
