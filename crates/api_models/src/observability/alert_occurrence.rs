use common_enums::observability::alert_rules::Severity;
use common_types::observability::{
    alert_occurrence::{AlertOccurrenceData, AlertOccurrenceSortField},
    pagination::{CursorPage, CursorPagination},
};
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertOccurrenceListFilters {
    pub rule_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertOccurrenceListRequest {
    #[serde(default)]
    pub filters: AlertOccurrenceListFilters,
    pub cursor_payload: CursorPagination<AlertOccurrenceSortField>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertOccurrenceResponse {
    pub id: String,
    pub rule_id: String,
    pub severity: Severity,
    pub occurrence_data: AlertOccurrenceData,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub last_modified_at: PrimitiveDateTime,
}

pub type AlertOccurrenceListPage = CursorPage<AlertOccurrenceResponse, AlertOccurrenceSortField>;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertLabelListConstraints {
    pub occurrence_id: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertLabelResponse {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertLabelListResponse {
    pub occurrence_id: String,
    pub labels: Vec<AlertLabelResponse>,
}
