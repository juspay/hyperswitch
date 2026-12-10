use diesel::prelude::*;
use error_stack::{report, ResultExt};

use crate::{
    errors::DatabaseError,
    observability::{
        alert_action::{AlertAction, AlertActionNew, AlertActionUpdateInternal},
        schema::alert_action::{self, dsl},
    },
    query::generics::{self, db_metrics::DatabaseOperation},
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertActionNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<AlertAction> {
        generics::generic_insert(conn, self).await
    }
}

impl AlertAction {
    pub async fn find_latest_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: String,
    ) -> StorageResult<Self> {
        let query = dsl::alert_action
            .filter(dsl::alert_action_id.eq(id))
            .order(dsl::version.desc())
            .select(Self::as_select());
        conn.track_first::<alert_action::table, _, _>(DatabaseOperation::FindOne, query)
            .await
            .map_err(|error| match error {
                diesel::result::Error::NotFound => report!(DatabaseError::NotFound),
                error => report!(error).change_context(DatabaseError::Others),
            })
    }

    pub async fn list_latest(
        conn: &DatabaseConnectionWithContext<'_>,
        rule_id: Option<String>,
    ) -> StorageResult<Vec<Self>> {
        let mut query = crate::list::into_boxed_list(
            dsl::alert_action
                .distinct_on(dsl::alert_action_id)
                .order((dsl::alert_action_id, dsl::version.desc()))
                .select(Self::as_select()),
        );
        if let Some(rule_id) = rule_id {
            query = query.filter(dsl::rule_id.eq(rule_id));
        }
        conn.track_load::<alert_action::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
    }

    pub async fn update_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: String,
        update: AlertActionUpdateInternal,
    ) -> StorageResult<Self> {
        generics::generic_update_by_id::<alert_action::table, _, _, _>(conn, id, update).await
    }
}
