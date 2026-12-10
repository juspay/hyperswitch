use common_enums::observability::alert_rules::AlertRuleStatus;
use diesel::prelude::*;
use error_stack::ResultExt;
use time::PrimitiveDateTime;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_rules::{AlertRule, AlertRuleNew, AlertRuleUpdateInternal},
        schema::alert_rule::{self, dsl},
    },
    query::generics::{self, db_metrics::DatabaseOperation},
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertRuleNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<AlertRule> {
        generics::generic_insert(conn, self).await
    }
}

impl AlertRule {
    pub async fn list_all(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        conn.track_load::<alert_rule::table, _, _>(DatabaseOperation::Filter, dsl::alert_rule)
            .await
            .change_context(DatabaseError::Others)
    }

    pub async fn list_due(
        conn: &DatabaseConnectionWithContext<'_>,
        now: PrimitiveDateTime,
    ) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_rule
            .filter(dsl::status.eq(AlertRuleStatus::Active))
            .filter(dsl::next_run_at.le(now));
        conn.track_load::<alert_rule::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
    }

    pub async fn find_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: String,
    ) -> StorageResult<Self> {
        generics::generic_find_by_id::<alert_rule::table, _, _>(conn, id).await
    }

    pub async fn update_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: String,
        update: AlertRuleUpdateInternal,
    ) -> StorageResult<Self> {
        generics::generic_update_by_id::<alert_rule::table, _, _, _>(conn, id, update).await
    }
}
