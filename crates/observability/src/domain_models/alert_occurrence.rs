//! A recorded alert fire.

use common_types::alert_rules::Severity;
use diesel_models::observability::alert_manager::alert_occurrence as storage;
pub use storage::{OccurrenceAnnotations, OccurrenceAnnotationsV1};
use time::PrimitiveDateTime;

#[derive(Clone, Debug, PartialEq)]
pub struct AlertOccurrence {
    pub id: String,
    pub rule_id: String,
    pub severity: Severity,
    pub annotations: OccurrenceAnnotations,
    pub created_at: PrimitiveDateTime,
}

impl From<AlertOccurrence> for storage::AlertOccurrenceNew {
    fn from(occurrence: AlertOccurrence) -> Self {
        Self {
            id: occurrence.id,
            rule_id: occurrence.rule_id,
            severity: occurrence.severity.to_string(),
            annotations: occurrence.annotations,
            created_at: occurrence.created_at,
            last_modified_at: occurrence.created_at,
        }
    }
}
