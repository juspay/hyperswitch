//! Request and response types for recorded alert fires.

use common_utils::types::list::PageSize;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorDirection {
    #[default]
    Next,
    Previous,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertOccurrenceListConstraints {
    pub rule_id: Option<String>,
    pub cursor_created_at: Option<PrimitiveDateTime>,
    pub cursor_id: Option<String>,
    #[serde(default)]
    pub direction: CursorDirection,
    #[serde(default)]
    pub limit: PageSize,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertOccurrenceCursor {
    pub created_at: PrimitiveDateTime,
    pub id: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertOccurrenceResponse {
    pub id: String,
    pub rule_id: String,
    pub occurrence_data: serde_json::Value,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertOccurrenceListResponse {
    pub items: Vec<AlertOccurrenceResponse>,
    pub next_cursor: Option<AlertOccurrenceCursor>,
    pub prev_cursor: Option<AlertOccurrenceCursor>,
}
