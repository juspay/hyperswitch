use common_types::alert_rules::stored::AlertRuleStatus;
use diesel::prelude::*;
use error_stack::report;
use time::PrimitiveDateTime;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::alert_rules::{AlertRule, AlertRuleNew},
        schema::alert_rules::{self, dsl},
    },
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertRule {
    pub async fn list(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_rules.order(dsl::id).select(Self::as_select());
        conn.track_load::<alert_rules::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    pub async fn find(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &str,
    ) -> StorageResult<Option<Self>> {
        let query = dsl::alert_rules
            .filter(dsl::id.eq(id.to_owned()))
            .select(Self::as_select());
        conn.track_first::<alert_rules::table, _, _>(DatabaseOperation::FindOne, query)
            .await
            .optional()
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    pub async fn list_active(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_rules
            .filter(dsl::status.eq(AlertRuleStatus::Active))
            .order(dsl::id)
            .select(Self::as_select());
        conn.track_load::<alert_rules::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    /// Active rules whose `next_run_at` has passed.
    pub async fn list_due(
        conn: &DatabaseConnectionWithContext<'_>,
        now: PrimitiveDateTime,
    ) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_rules
            .filter(dsl::status.eq(AlertRuleStatus::Active))
            .filter(dsl::next_run_at.le(now))
            .order(dsl::id)
            .select(Self::as_select());
        conn.track_load::<alert_rules::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    /// Move an active rule's `next_run_at` from `seen` to `next`. `false` when the rule changed
    /// since it was read (another caller claimed it, or it was replaced or deactivated).
    pub async fn claim(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &str,
        seen: PrimitiveDateTime,
        next: PrimitiveDateTime,
    ) -> StorageResult<bool> {
        let query = diesel::update(
            dsl::alert_rules
                .filter(dsl::id.eq(id.to_owned()))
                .filter(dsl::status.eq(AlertRuleStatus::Active))
                .filter(dsl::next_run_at.eq(seen)),
        )
        .set(dsl::next_run_at.eq(next));
        conn.track_execute::<alert_rules::table, _>(DatabaseOperation::Update, query)
            .await
            .map(|updated| updated == 1)
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    /// `false` when no rule has this id.
    pub async fn delete(conn: &DatabaseConnectionWithContext<'_>, id: &str) -> StorageResult<bool> {
        let query = diesel::delete(dsl::alert_rules.filter(dsl::id.eq(id.to_owned())));
        conn.track_execute::<alert_rules::table, _>(DatabaseOperation::Delete, query)
            .await
            .map(|deleted| deleted > 0)
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}

impl AlertRuleNew {
    /// Create the rule. `None` when a rule already has this id.
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<Option<AlertRule>> {
        let query = diesel::insert_into(alert_rules::table)
            .values(self)
            .on_conflict(dsl::id)
            .do_nothing()
            .returning(AlertRule::as_returning());
        conn.track_get_result::<alert_rules::table, _, _>(DatabaseOperation::Insert, query)
            .await
            .optional()
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    /// Replace everything but `created_at` of the rule with this id. `None` when no rule has it.
    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<Option<AlertRule>> {
        let Self {
            id,
            name,
            status,
            alerts_configuration,
            next_run_at,
        } = self;
        let query = diesel::update(dsl::alert_rules.filter(dsl::id.eq(id)))
            .set((
                dsl::name.eq(name),
                dsl::status.eq(status),
                dsl::alerts_configuration.eq(alerts_configuration),
                dsl::next_run_at.eq(next_run_at),
                dsl::last_modified_at.eq(diesel::dsl::now),
            ))
            .returning(AlertRule::as_returning());
        conn.track_get_result::<alert_rules::table, _, _>(DatabaseOperation::UpdateOne, query)
            .await
            .optional()
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}
