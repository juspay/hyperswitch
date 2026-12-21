use diesel::{associations::HasTable, Table};
use error_stack::ResultExt;

use super::generics;
#[cfg(feature = "v1")]
use crate::backend::schema::refund::dsl;
#[cfg(feature = "v2")]
use crate::backend::schema_v2::refund::dsl;
use crate::{
    errors, kv,
    refund::{Refund, RefundNew, RefundUpdate, RefundUpdateInternal},
    DatabaseConnectionWithContext, StorageResult,
};

impl RefundNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Refund> {
        Box::pin(generics::generic_insert(conn, self)).await
    }

    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for refund")
    }
}

#[cfg(feature = "v1")]
impl Refund {
    /// The refunds matching `predicate`, newest first, one page at a time. Written like
    /// `PaymentIntent::filter_newest_first` so both lists keep the SQL they had.
    #[cfg(feature = "v1")]
    pub async fn filter_newest_first(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: crate::backend::BoxedPred<<Self as HasTable>::Table>,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> StorageResult<Vec<Self>> {
        use diesel::QueryDsl;

        use crate::backend::{Ordering, Predicate};

        let order = dsl::created_at.desc();
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return crate::mongo::exec::filter(
                conn,
                mongo,
                "refund",
                predicate.mongo_filter(),
                limit,
                offset,
                Some(order.mongo_sort()),
            )
            .await;
        }
        let mut query = crate::list::into_boxed_list(
            <Self as HasTable>::table()
                .filter(predicate.into_pg())
                .order(order.into_pg()),
        );
        if let Some(limit) = limit {
            query = query.limit(limit);
        }
        if let Some(offset) = offset {
            query = query.offset(offset);
        }
        conn.track_get_results::<<Self as HasTable>::Table, _, Self>(
            generics::db_metrics::DatabaseOperation::Filter,
            query,
        )
        .await
        .map_err(error_stack::Report::from)
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error filtering refund records")
    }

    /// How many refunds match `predicate`.
    #[cfg(feature = "v1")]
    pub async fn count_matching(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: crate::backend::BoxedPred<<Self as HasTable>::Table>,
    ) -> StorageResult<usize> {
        generics::generic_count::<<Self as HasTable>::Table, _>(conn, predicate).await
    }

    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        refund: RefundUpdate,
    ) -> StorageResult<Self> {
        let processor_merchant_id = self
            .processor_merchant_id
            .clone()
            .unwrap_or_else(|| self.merchant_id.clone());
        match generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::refund_id
                .eq(self.refund_id.to_owned())
                .and(dsl::processor_merchant_id.eq(processor_merchant_id)),
            RefundUpdateInternal::from(refund).populate_derived_fields(&self),
        )
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            result => result,
        }
    }

    // Fallback function for stagger release - updates by merchant_id when processor_merchant_id is NULL
    pub async fn update_by_merchant_id(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        refund: RefundUpdate,
    ) -> StorageResult<Self> {
        let processor_merchant_id = self
            .processor_merchant_id
            .clone()
            .unwrap_or_else(|| self.merchant_id.clone());
        match generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::refund_id
                .eq(self.refund_id.to_owned())
                .and(dsl::merchant_id.eq(processor_merchant_id)),
            RefundUpdateInternal::from(refund).populate_derived_fields(&self),
        )
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            result => result,
        }
    }

    // This is required to be changed for KV.
    pub async fn find_by_processor_merchant_id_refund_id(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::refund_id.eq(refund_id.to_owned())),
        )
        .await
    }

    // Fallback function for stagger release - queries by merchant_id when processor_merchant_id is NULL
    pub async fn find_by_merchant_id_refund_id(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::refund_id.eq(refund_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_processor_merchant_id_connector_refund_id_connector(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        connector_refund_id: &str,
        connector: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::connector_refund_id.eq(connector_refund_id.to_owned()))
                .and(dsl::connector.eq(connector.to_owned())),
        )
        .await
    }

    // Fallback function for stagger release - queries by merchant_id when processor_merchant_id is NULL
    pub async fn find_by_merchant_id_connector_refund_id_connector(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        connector_refund_id: &str,
        connector: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::connector_refund_id.eq(connector_refund_id.to_owned()))
                .and(dsl::connector.eq(connector.to_owned())),
        )
        .await
    }

    pub async fn find_by_internal_reference_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        internal_reference_id: &str,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::internal_reference_id.eq(internal_reference_id.to_owned())),
        )
        .await
    }

    // Fallback function for stagger release - queries by merchant_id when processor_merchant_id is NULL
    pub async fn find_by_internal_reference_id_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        internal_reference_id: &str,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::internal_reference_id.eq(internal_reference_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_processor_merchant_id_connector_transaction_id(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        connector_transaction_id: &str,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<
            <Self as HasTable>::Table,
            _,
            crate::backend::NoOrder<<<Self as HasTable>::Table as Table>::PrimaryKey>,
            _,
        >(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .or(dsl::processor_merchant_id
                    .is_null()
                    .and(dsl::merchant_id.eq(processor_merchant_id.to_owned())))
                .and(dsl::connector_transaction_id.eq(connector_transaction_id.to_owned())),
            None,
            None,
            None,
        )
        .await
    }

    pub async fn find_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<
            <Self as HasTable>::Table,
            _,
            crate::backend::NoOrder<<<Self as HasTable>::Table as Table>::PrimaryKey>,
            _,
        >(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .or(dsl::processor_merchant_id
                    .is_null()
                    .and(dsl::merchant_id.eq(processor_merchant_id.to_owned())))
                .and(dsl::payment_id.eq(payment_id.to_owned())),
            None,
            None,
            None,
        )
        .await
    }
}

#[cfg(feature = "v2")]
impl Refund {
    pub async fn update_with_id(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        refund: RefundUpdate,
    ) -> StorageResult<Self> {
        match generics::generic_update_by_id::<<Self as HasTable>::Table, _, _, _>(
            conn,
            self.id.to_owned(),
            RefundUpdateInternal::from(refund),
        )
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            result => result,
        }
    }

    pub async fn find_by_global_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &common_utils::id_type::GlobalRefundId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::id.eq(id.to_owned()),
        )
        .await
    }

    pub async fn find_by_merchant_id_connector_transaction_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        connector_transaction_id: &str,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<
            <Self as HasTable>::Table,
            _,
            crate::backend::NoOrder<<<Self as HasTable>::Table as Table>::PrimaryKey>,
            _,
        >(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::connector_transaction_id.eq(connector_transaction_id.to_owned())),
            None,
            None,
            None,
        )
        .await
    }
}

impl RefundUpdate {
    #[cfg(feature = "v1")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        refund_id: String,
        processor_merchant_id: common_utils::id_type::MerchantId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<Refund as HasTable>::Table, _, _>(
            conn,
            dsl::refund_id
                .eq(refund_id)
                .and(dsl::processor_merchant_id.eq(processor_merchant_id)),
            RefundUpdateInternal::from(self),
        )
        .await
        .attach_printable("Failed to generate update query for refund")
    }

    #[cfg(feature = "v2")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        id: common_utils::id_type::GlobalRefundId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_by_id::<<Refund as HasTable>::Table, _, _>(
            conn,
            id,
            RefundUpdateInternal::from(self),
        )
        .await
        .attach_printable("Failed to generate update query for refund")
    }
}
