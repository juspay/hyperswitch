use diesel::associations::HasTable;

use crate::{
    observability::alert_action_data::{AlertActionData, AlertActionDataNew},
    query::generics,
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertActionDataNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<AlertActionData> {
        generics::generic_insert(conn, self).await
    }
}

impl AlertActionData {
    pub async fn find_optional_by_occurrence_id_action_id(
        conn: &DatabaseConnectionWithContext<'_>,
        occurrence_id: String,
        action_id: String,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_by_id_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            (occurrence_id, action_id),
        )
        .await
    }
}
