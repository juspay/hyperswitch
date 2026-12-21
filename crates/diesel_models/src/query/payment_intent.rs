use diesel::associations::HasTable;
use error_stack::ResultExt;

use super::generics;
#[cfg(feature = "v1")]
use crate::backend::schema::payment_intent::dsl;
#[cfg(feature = "v2")]
use crate::backend::schema_v2::payment_intent::dsl;
use crate::{
    errors, kv,
    payment_intent::{self, PaymentIntent, PaymentIntentNew},
    DatabaseConnectionWithContext, StorageResult,
};

impl PaymentIntentNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<PaymentIntent> {
        Box::pin(generics::generic_insert(conn, self)).await
    }

    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for payment intent")
    }
}

impl PaymentIntent {
    /// The payment_intents matching `predicate`, newest first, one page at a time. Concrete rather
    /// than `generic_filter`, whose bounds take rustc minutes to prove for this wide table.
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
                "payment_intent",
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
        .attach_printable("Error filtering payment_intent records")
    }

    #[cfg(feature = "v2")]
    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payment_intent_update: payment_intent::PaymentIntentUpdateInternal,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_by_id::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(conn, self.id.to_owned(), payment_intent_update))
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            Ok(payment_intent) => Ok(payment_intent),
        }
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_global_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &common_utils::id_type::GlobalPaymentId,
    ) -> StorageResult<Self> {
        generics::generic_find_by_id::<<Self as HasTable>::Table, _, _>(conn, id.to_owned()).await
    }

    #[cfg(feature = "v1")]
    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payment_intent: payment_intent::PaymentIntentUpdate,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_with_results::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::payment_id
                .eq(self.payment_id.to_owned())
                .and(dsl::processor_merchant_id.eq(self.processor_merchant_id.to_owned())),
            payment_intent::PaymentIntentUpdateInternal::from(payment_intent),
        ))
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            Ok(mut payment_intents) => payment_intents
                .pop()
                .ok_or(error_stack::report!(errors::DatabaseError::NotFound)),
        }
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_merchant_reference_id_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_reference_id: &str,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::merchant_reference_id.eq(merchant_reference_id.to_owned())),
        )
        .await
    }

    // This query should be removed in the future because direct queries to the intent table without an intent ID are not allowed.
    // In an active-active setup, a lookup table should be implemented, and the merchant reference ID will serve as the idempotency key.
    #[cfg(feature = "v2")]
    pub async fn find_by_merchant_reference_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_reference_id: &common_utils::id_type::PaymentReferenceId,
        profile_id: &common_utils::id_type::ProfileId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::profile_id
                .eq(profile_id.to_owned())
                .and(dsl::merchant_reference_id.eq(merchant_reference_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_payment_id_processor_merchant_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        profile_id: &common_utils::id_type::ProfileId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned()))
                .and(dsl::profile_id.eq(profile_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v2")]
    pub async fn find_optional_by_merchant_reference_id_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_reference_id: &str,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::merchant_reference_id.eq(merchant_reference_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_optional_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned())),
        )
        .await
    }
}

#[cfg(feature = "v1")]
impl payment_intent::PaymentIntentUpdate {
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        payment_id: common_utils::id_type::PaymentId,
        processor_merchant_id: Option<common_utils::id_type::MerchantId>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<PaymentIntent as HasTable>::Table, _, _>(
            conn,
            dsl::payment_id
                .eq(payment_id)
                .and(dsl::processor_merchant_id.eq(processor_merchant_id)),
            payment_intent::PaymentIntentUpdateInternal::from(self),
        )
        .await
        .attach_printable("Failed to generate update query for payment intent")
    }
}

#[cfg(feature = "v2")]
impl payment_intent::PaymentIntentUpdateInternal {
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        id: common_utils::id_type::GlobalPaymentId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_by_id::<<PaymentIntent as HasTable>::Table, _, _>(conn, id, self)
            .await
            .attach_printable("Failed to generate update query for payment intent")
    }
}
