#[cfg(feature = "postgres")]
use error_stack::ResultExt;

use super::generics;
#[cfg(feature = "v1")]
use crate::backend::schema::refund::dsl;
#[cfg(feature = "v2")]
use crate::backend::schema_v2::refund::dsl;
#[cfg(feature = "kv_store")]
use crate::kv;
use crate::{
    backend::{HasTable, Table},
    errors,
    refund::{Refund, RefundNew, RefundUpdate, RefundUpdateInternal},
    DatabaseConnectionWithContext, StorageResult,
};

impl RefundNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Refund> {
        Box::pin(generics::generic_insert(conn, self)).await
    }

    #[cfg(feature = "kv_store")]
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
    #[cfg(feature = "kv_store")]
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

    #[cfg(feature = "kv_store")]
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

#[cfg(feature = "v1")]
impl_list_queries!(Refund, "refund");

impl_grouped_count!(Refund, "refund", dsl::refund_status, refund_status: common_enums::RefundStatus);

#[cfg(all(feature = "v1", feature = "mongodb"))]
impl Refund {
    /// The refunds filter's distinct connectors, currencies and statuses among the refunds
    /// matching `predicate`, each sorted, on MongoDB. Enum values sort by their stored text.
    pub async fn filter_values_on_mongo(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: crate::backend::BoxedPred<<Self as HasTable>::Table>,
    ) -> StorageResult<(
        Vec<String>,
        Vec<common_enums::Currency>,
        Vec<common_enums::RefundStatus>,
    )> {
        use crate::{backend::Predicate, mongo::exec};

        let mongo = conn.mongo().ok_or_else(|| {
            error_stack::report!(errors::DatabaseError::Others)
                .attach_printable("not a MongoDB connection")
        })?;
        let filter = predicate.mongo_filter();
        let connector = exec::distinct::<distinct::Connector>(
            conn,
            mongo,
            "refund",
            filter.clone(),
            "connector",
        )
        .await?;
        let currency =
            exec::distinct::<distinct::Currency>(conn, mongo, "refund", filter.clone(), "currency")
                .await?;
        let refund_status = exec::distinct::<distinct::RefundStatus>(
            conn,
            mongo,
            "refund",
            filter,
            "refund_status",
        )
        .await?;
        Ok((
            connector.into_iter().map(|row| row.connector).collect(),
            currency.into_iter().map(|row| row.currency).collect(),
            refund_status
                .into_iter()
                .map(|row| row.refund_status)
                .collect(),
        ))
    }
}

/// One-column rows of the refunds filter's `SELECT DISTINCT` queries on MongoDB.
#[cfg(all(feature = "v1", feature = "mongodb"))]
mod distinct {
    #[derive(router_derive::MongoDocument)]
    pub(super) struct Connector {
        pub connector: String,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct Currency {
        pub currency: common_enums::Currency,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct RefundStatus {
        pub refund_status: common_enums::RefundStatus,
    }
}
