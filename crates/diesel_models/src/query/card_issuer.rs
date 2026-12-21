use common_utils::id_type;
use diesel::{associations::HasTable, QueryDsl};
use error_stack::ResultExt;

use super::{generics, generics::db_metrics::DatabaseOperation};
use crate::{
    backend::schema::card_issuers::dsl,
    card_issuer::{CardIssuer, CardIssuerListItem, NewCardIssuer, UpdateCardIssuer},
    errors, DatabaseConnectionWithContext, StorageResult,
};

impl CardIssuer {
    pub async fn list_all(
        conn: &DatabaseConnectionWithContext<'_>,
        limit: i64,
    ) -> StorageResult<Vec<CardIssuerListItem>> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::backend::Ordering;
            return crate::mongo::exec::filter(
                conn,
                mongo,
                "card_issuers",
                Ok(bson::Document::new()),
                Some(limit),
                None,
                Some(dsl::issuer_name.asc().mongo_sort()),
            )
            .await;
        }
        let query =
            crate::list::into_boxed_list(<Self as HasTable>::table().order(dsl::issuer_name.asc()))
                .select((dsl::id, dsl::issuer_name))
                .limit(limit);

        conn.track_get_results::<Self, _, CardIssuerListItem>(DatabaseOperation::Filter, query)
            .await
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error while listing card issuers")
    }

    pub async fn find_by_ids(
        conn: &DatabaseConnectionWithContext<'_>,
        ids: Vec<id_type::CardIssuerId>,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<
            <Self as HasTable>::Table,
            _,
            crate::backend::NoOrder<<<Self as HasTable>::Table as diesel::Table>::PrimaryKey>,
            Self,
        >(conn, dsl::id.eq_any(ids), None, None, None)
        .await
    }

    pub async fn update(
        conn: &DatabaseConnectionWithContext<'_>,
        id: id_type::CardIssuerId,
        data: UpdateCardIssuer,
    ) -> StorageResult<Self> {
        generics::generic_update_by_id::<<Self as HasTable>::Table, _, _, _>(conn, id, data).await
    }

    pub async fn delete_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: id_type::CardIssuerId,
    ) -> StorageResult<bool> {
        generics::generic_delete::<<Self as HasTable>::Table, _>(conn, dsl::id.eq(id)).await
    }
}

impl NewCardIssuer {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<CardIssuer> {
        generics::generic_insert(conn, self).await
    }
}
