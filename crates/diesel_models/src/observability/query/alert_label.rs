use diesel::prelude::*;
use error_stack::ResultExt;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_label::{AlertLabel, AlertLabelNew},
        schema::alert_label::{self, dsl},
    },
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertLabelNew {
    pub async fn batch_insert(
        labels: Vec<Self>,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<Vec<AlertLabel>> {
        let query = diesel::insert_into(dsl::alert_label).values(labels);
        conn.track_get_results::<alert_label::table, _, _>(DatabaseOperation::Insert, query)
            .await
            .change_context(DatabaseError::Others)
    }
}

impl AlertLabel {
    pub async fn list_by_occurrence_id(
        conn: &DatabaseConnectionWithContext<'_>,
        occurrence_id: String,
    ) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_label.filter(dsl::occurrence_id.eq(occurrence_id));
        conn.track_load::<alert_label::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
    }
}
