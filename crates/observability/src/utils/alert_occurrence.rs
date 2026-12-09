use common_types::observability::{
    alert_occurrence::{AlertOccurrenceCursor, AlertOccurrenceSortField},
    pagination::CursorSort,
};

use crate::domain_models::alert_occurrence::AlertOccurrence;

impl CursorSort<AlertOccurrence> for AlertOccurrenceSortField {
    fn cursor_at(&self, item: &AlertOccurrence) -> Self {
        match self {
            Self::CreatedAt { .. } => Self::CreatedAt {
                cursor_value: Some(AlertOccurrenceCursor {
                    created_at: item.created_at,
                    id: item.id.clone(),
                }),
            },
        }
    }

    fn cursor_supplied(&self) -> bool {
        match self {
            Self::CreatedAt { cursor_value } => cursor_value.is_some(),
        }
    }
}
