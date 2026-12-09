use common_enums::observability::cursor::CursorDirection;
use common_types::observability::{
    alert_occurrence::AlertOccurrenceSortField, pagination::PaginationQuery,
};
use diesel::prelude::*;
use error_stack::ResultExt;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_occurrence::{AlertOccurrence, AlertOccurrenceNew},
        schema::alert_occurrence::{self, dsl},
        CursorPage,
    },
    query::generics::{self, db_metrics::DatabaseOperation},
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertOccurrenceNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<AlertOccurrence> {
        generics::generic_insert(conn, self).await
    }
}

impl AlertOccurrence {
    pub async fn find_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: String,
    ) -> StorageResult<Self> {
        generics::generic_find_by_id::<alert_occurrence::table, _, _>(conn, id).await
    }

    pub async fn list_page(
        conn: &DatabaseConnectionWithContext<'_>,
        rule_id: Option<String>,
        pagination: PaginationQuery<AlertOccurrenceSortField>,
    ) -> StorageResult<CursorPage<Self>> {
        let ascending = pagination.ascending();
        let page_size = usize::from(pagination.fetch_limit);
        let AlertOccurrenceSortField::CreatedAt { cursor_value } = pagination.sort_by;
        let mut query = crate::list::into_boxed_list(dsl::alert_occurrence);
        if let Some(rule_id) = rule_id {
            query = query.filter(dsl::rule_id.eq(rule_id));
        }
        if let Some(cursor) = cursor_value {
            query = if ascending {
                query.filter(
                    dsl::created_at.gt(cursor.created_at).or(dsl::created_at
                        .eq(cursor.created_at)
                        .and(dsl::id.gt(cursor.id))),
                )
            } else {
                query.filter(
                    dsl::created_at.lt(cursor.created_at).or(dsl::created_at
                        .eq(cursor.created_at)
                        .and(dsl::id.lt(cursor.id))),
                )
            };
        }
        query = if ascending {
            query.order((dsl::created_at.asc(), dsl::id.asc()))
        } else {
            query.order((dsl::created_at.desc(), dsl::id.desc()))
        };
        // One row beyond the page tells whether more exist.
        let query = query
            .limit(i64::from(pagination.fetch_limit).saturating_add(1))
            .select(Self::as_select());
        let mut occurrences = conn
            .track_load::<alert_occurrence::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)?;
        let has_more = occurrences.len() > page_size;
        occurrences.truncate(page_size);
        if pagination.direction == CursorDirection::Previous {
            occurrences.reverse();
        }
        Ok(CursorPage {
            rows: occurrences,
            has_more,
        })
    }
}
