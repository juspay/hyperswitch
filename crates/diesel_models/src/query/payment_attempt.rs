#[cfg(feature = "v1")]
use std::collections::HashSet;

#[cfg(feature = "postgres")]
use diesel::QueryDsl;
#[cfg(feature = "v1")]
use error_stack::{report, ResultExt};

use super::generics;
#[cfg(feature = "v1")]
use crate::backend::schema::payment_attempt::dsl;
#[cfg(feature = "v2")]
use crate::backend::schema_v2::payment_attempt::dsl;
#[cfg(feature = "kv_store")]
use crate::kv;
#[cfg(all(feature = "v1", feature = "mongodb"))]
use crate::mongo::attempt_lookup;
#[cfg(feature = "postgres")]
use crate::query::generics::db_metrics;
use crate::{
    backend::{HasTable, Table},
    enums,
    errors::DatabaseError,
    payment_attempt::{PaymentAttempt, PaymentAttemptNew, PaymentAttemptUpdateInternal},
    DatabaseConnectionWithContext, StorageResult,
};
#[cfg(feature = "v1")]
use crate::{enums::IntentStatus, payment_attempt::PaymentAttemptUpdate, PaymentIntent};

impl PaymentAttemptNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<PaymentAttempt> {
        let attempt: PaymentAttempt = Box::pin(generics::generic_insert(conn, self)).await?;
        // On a sharded MongoDB, so that a webhook naming this attempt reads one shard.
        #[cfg(all(feature = "v1", feature = "mongodb"))]
        attempt_lookup::record(
            conn,
            &attempt,
            &[
                attempt_lookup::Key::AttemptId,
                attempt_lookup::Key::ConnectorTransactionId,
            ],
        )
        .await;
        Ok(attempt)
    }

    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for payment attempt")
    }
}

impl PaymentAttempt {
    #[cfg(feature = "v1")]
    pub async fn update_with_attempt_id(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payment_attempt: PaymentAttemptUpdate,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            // payment_id never changes, so it narrows nothing; it routes the write to one shard
            // when MongoDB shards payment_attempt on payment_id.
            dsl::attempt_id
                .eq(self.attempt_id.to_owned())
                .and(dsl::processor_merchant_id.eq(self.processor_merchant_id.to_owned()))
                .and(dsl::payment_id.eq(self.payment_id.to_owned())),
            PaymentAttemptUpdateInternal::from(payment_attempt).populate_derived_fields(&self),
        ))
        .await
        {
            Err(error) => match error.current_context() {
                DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            Ok(updated) => {
                let updated: Self = updated;
                // A new connector transaction id (the connector's answer set or changed it): on
                // a sharded MongoDB, record it so that a webhook naming it reads one shard. The
                // row for an earlier id stays, as that id still finds no other attempt.
                #[cfg(feature = "mongodb")]
                if updated.connector_transaction_id.is_some()
                    && updated.connector_transaction_id != self.connector_transaction_id
                {
                    attempt_lookup::record(
                        conn,
                        &updated,
                        &[attempt_lookup::Key::ConnectorTransactionId],
                    )
                    .await;
                }
                Ok(updated)
            }
        }
    }

    #[cfg(feature = "v2")]
    pub async fn update_with_attempt_id(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payment_attempt: PaymentAttemptUpdateInternal,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn, dsl::id.eq(self.id.to_owned()), payment_attempt
        ))
        .await
        {
            Err(error) => match error.current_context() {
                DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            result => result,
        }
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

    #[cfg(feature = "v1")]
    pub async fn find_by_connector_transaction_id_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        connector_transaction_id: &common_utils::types::ConnectorTransactionId,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::connector_transaction_id
                .eq(connector_transaction_id.get_id().to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned()))
                .and(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_last_successful_attempt_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        // perform ordering on the application level instead of database level
        generics::generic_filter::<<Self as HasTable>::Table, _, _, Self>(
            conn,
            dsl::payment_id
                .eq(payment_id.to_owned())
                .and(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned()))
                .and(dsl::status.eq(enums::AttemptStatus::Charged)),
            Some(1),
            None,
            Some(dsl::modified_at.desc()),
        )
        .await?
        .into_iter()
        .nth(0)
        .ok_or(report!(DatabaseError::NotFound))
    }

    #[cfg(feature = "v1")]
    pub async fn find_last_successful_or_partially_captured_attempt_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        // perform ordering on the application level instead of database level
        generics::generic_filter::<<Self as HasTable>::Table, _, _, Self>(
            conn,
            dsl::payment_id
                .eq(payment_id.to_owned())
                .and(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned()))
                .and(
                    dsl::status
                        .eq(enums::AttemptStatus::Charged)
                        .or(dsl::status.eq(enums::AttemptStatus::PartialCharged)),
                ),
            Some(1),
            None,
            Some(dsl::modified_at.desc()),
        )
        .await?
        .into_iter()
        .nth(0)
        .ok_or(report!(DatabaseError::NotFound))
    }

    #[cfg(feature = "v2")]
    pub async fn find_last_successful_or_partially_captured_attempt_by_payment_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::GlobalPaymentId,
    ) -> StorageResult<Self> {
        // perform ordering on the application level instead of database level
        generics::generic_filter::<<Self as HasTable>::Table, _, _, Self>(
            conn,
            dsl::payment_id.eq(payment_id.to_owned()).and(
                dsl::status
                    .eq(enums::AttemptStatus::Charged)
                    .or(dsl::status.eq(enums::AttemptStatus::PartialCharged)),
            ),
            Some(1),
            None,
            Some(dsl::modified_at.desc()),
        )
        .await?
        .into_iter()
        .nth(0)
        .ok_or(report!(DatabaseError::NotFound))
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_processor_merchant_id_connector_txn_id(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        connector_txn_id: &str,
    ) -> StorageResult<Self> {
        let (txn_id, txn_data) = common_utils::types::ConnectorTransactionId::form_id_and_data(
            connector_txn_id.to_string(),
        );
        let connector_transaction_id = txn_id
            .get_txn_id(txn_data.as_ref())
            .change_context(DatabaseError::Others)
            .attach_printable_lazy(|| {
                format!("Failed to retrieve txn_id for ({txn_id:?}, {txn_data:?})")
            })?;
        // On a sharded MongoDB the query below asks every shard; the lookup row names the shard.
        #[cfg(feature = "mongodb")]
        if let Some((payment_id, attempt_id)) = attempt_lookup::find(
            conn,
            attempt_lookup::Key::ConnectorTransactionId,
            processor_merchant_id,
            connector_transaction_id,
        )
        .await
        {
            if let Some(attempt) =
                generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
                    conn,
                    dsl::payment_id
                        .eq(payment_id)
                        .and(dsl::attempt_id.eq(attempt_id))
                        .and(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned()))
                        .and(dsl::connector_transaction_id.eq(connector_transaction_id.to_owned())),
                )
                .await?
            {
                return Ok(attempt);
            }
        }
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::connector_transaction_id.eq(connector_transaction_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_profile_id_connector_transaction_id(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        connector_txn_id: &str,
    ) -> StorageResult<Self> {
        let (txn_id, txn_data) = common_utils::types::ConnectorTransactionId::form_id_and_data(
            connector_txn_id.to_string(),
        );
        let connector_transaction_id = txn_id
            .get_txn_id(txn_data.as_ref())
            .change_context(DatabaseError::Others)
            .attach_printable_lazy(|| {
                format!("Failed to retrieve txn_id for ({txn_id:?}, {txn_data:?})")
            })?;
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::profile_id
                .eq(profile_id.to_owned())
                .and(dsl::connector_payment_id.eq(connector_transaction_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_processor_merchant_id_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        attempt_id: &str,
    ) -> StorageResult<Self> {
        // On a sharded MongoDB the query below asks every shard; the lookup row names the shard.
        #[cfg(feature = "mongodb")]
        if let Some((payment_id, _)) = attempt_lookup::find(
            conn,
            attempt_lookup::Key::AttemptId,
            processor_merchant_id,
            attempt_id,
        )
        .await
        {
            if let Some(attempt) =
                generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
                    conn,
                    dsl::payment_id
                        .eq(payment_id)
                        .and(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned()))
                        .and(dsl::attempt_id.eq(attempt_id.to_owned())),
                )
                .await?
            {
                return Ok(attempt);
            }
        }
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::attempt_id.eq(attempt_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &common_utils::id_type::GlobalAttemptId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::id.eq(id.to_owned()),
        )
        .await
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_payment_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::GlobalPaymentId,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<<Self as HasTable>::Table, _, _, _>(
            conn,
            dsl::payment_id.eq(payment_id.to_owned()),
            None,
            None,
            Some(dsl::created_at.asc()),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_payment_id_processor_merchant_id_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        attempt_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::payment_id.eq(payment_id.to_owned()).and(
                dsl::processor_merchant_id
                    .eq(processor_merchant_id.to_owned())
                    .and(dsl::attempt_id.eq(attempt_id.to_owned())),
            ),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_processor_merchant_id_payment_id(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        payment_id: &common_utils::id_type::PaymentId,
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
                .and(dsl::payment_id.eq(payment_id.to_owned())),
            None,
            None,
            None,
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn get_filters_for_payments(
        conn: &DatabaseConnectionWithContext<'_>,
        pi: &[PaymentIntent],
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<(
        Vec<String>,
        Vec<enums::Currency>,
        Vec<IntentStatus>,
        Vec<enums::PaymentMethod>,
        Vec<enums::PaymentMethodType>,
        Vec<enums::AuthenticationType>,
    )> {
        let active_attempts: Vec<String> = pi
            .iter()
            .map(|payment_intent| payment_intent.clone().active_attempt_id)
            .collect();

        let intent_status: Vec<IntentStatus> = pi
            .iter()
            .map(|payment_intent| payment_intent.status)
            .collect::<HashSet<IntentStatus>>()
            .into_iter()
            .collect();

        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::backend::Predicate;

            let attempts = dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::attempt_id.eq_any(active_attempts))
                .mongo_filter();
            let connector = crate::mongo::exec::distinct::<distinct::Connector>(
                conn,
                mongo,
                "payment_attempt",
                attempts.clone(),
                "connector",
            )
            .await?;
            let currency = crate::mongo::exec::distinct::<distinct::Currency>(
                conn,
                mongo,
                "payment_attempt",
                attempts.clone(),
                "currency",
            )
            .await?;
            let payment_method = crate::mongo::exec::distinct::<distinct::PaymentMethod>(
                conn,
                mongo,
                "payment_attempt",
                attempts.clone(),
                "payment_method",
            )
            .await?;
            let payment_method_type = crate::mongo::exec::distinct::<distinct::PaymentMethodType>(
                conn,
                mongo,
                "payment_attempt",
                attempts.clone(),
                "payment_method_type",
            )
            .await?;
            let authentication_type = crate::mongo::exec::distinct::<distinct::AuthenticationType>(
                conn,
                mongo,
                "payment_attempt",
                attempts,
                "authentication_type",
            )
            .await?;
            return Ok((
                connector
                    .into_iter()
                    .filter_map(|row| row.connector)
                    .collect(),
                currency
                    .into_iter()
                    .filter_map(|row| row.currency)
                    .collect(),
                intent_status,
                payment_method
                    .into_iter()
                    .filter_map(|row| row.payment_method)
                    .collect(),
                payment_method_type
                    .into_iter()
                    .filter_map(|row| row.payment_method_type)
                    .collect(),
                authentication_type
                    .into_iter()
                    .filter_map(|row| row.authentication_type)
                    .collect(),
            ));
        }
        #[cfg(feature = "postgres")]
        {
            let filter = <Self as HasTable>::table()
                .filter(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned()))
                .filter(dsl::attempt_id.eq_any(active_attempts));

            let filter_connector = conn
                .track_get_results::<<Self as HasTable>::Table, _, Option<String>>(
                    db_metrics::DatabaseOperation::Filter,
                    filter.clone().select(dsl::connector).distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by connector")?
                .into_iter()
                .flatten()
                .collect::<Vec<String>>();

            let filter_currency = conn
                .track_get_results::<<Self as HasTable>::Table, _, Option<enums::Currency>>(
                    db_metrics::DatabaseOperation::Filter,
                    filter.clone().select(dsl::currency).distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by currency")?
                .into_iter()
                .flatten()
                .collect::<Vec<enums::Currency>>();

            let filter_payment_method = conn
                .track_get_results::<<Self as HasTable>::Table, _, Option<enums::PaymentMethod>>(
                    db_metrics::DatabaseOperation::Filter,
                    filter.clone().select(dsl::payment_method).distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by payment method")?
                .into_iter()
                .flatten()
                .collect::<Vec<enums::PaymentMethod>>();

            let filter_payment_method_type = conn
                .track_get_results::<<Self as HasTable>::Table, _, Option<enums::PaymentMethodType>>(
                    db_metrics::DatabaseOperation::Filter,
                    filter.clone().select(dsl::payment_method_type).distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by payment method type")?
                .into_iter()
                .flatten()
                .collect::<Vec<enums::PaymentMethodType>>();

            let filter_authentication_type = conn
                .track_get_results::<<Self as HasTable>::Table, _, Option<enums::AuthenticationType>>(
                    db_metrics::DatabaseOperation::Filter,
                    filter.clone().select(dsl::authentication_type).distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by authentication type")?
                .into_iter()
                .flatten()
                .collect::<Vec<enums::AuthenticationType>>();

            Ok((
                filter_connector,
                filter_currency,
                intent_status,
                filter_payment_method,
                filter_payment_method_type,
                filter_authentication_type,
            ))
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    #[cfg(feature = "v2")]
    #[allow(clippy::too_many_arguments)]
    pub async fn get_total_count_of_attempts(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        active_attempt_ids: &[String],
        connector: Option<Vec<String>>,
        payment_method_type: Option<Vec<enums::PaymentMethod>>,
        payment_method_subtype: Option<Vec<enums::PaymentMethodType>>,
        authentication_type: Option<Vec<enums::AuthenticationType>>,
        merchant_connector_id: Option<Vec<common_utils::id_type::MerchantConnectorAccountId>>,
        card_network: Option<Vec<enums::CardNetwork>>,
    ) -> StorageResult<i64> {
        let mut filter = crate::list::into_boxed_list(
            <Self as HasTable>::table()
                .count()
                .filter(dsl::merchant_id.eq(merchant_id.to_owned()))
                .filter(dsl::id.eq_any(active_attempt_ids.to_owned())),
        );

        if let Some(connectors) = connector {
            filter = filter.filter(dsl::connector.eq_any(connectors));
        }

        if let Some(payment_method_types) = payment_method_type {
            filter = filter.filter(dsl::payment_method_type_v2.eq_any(payment_method_types));
        }
        if let Some(payment_method_subtypes) = payment_method_subtype {
            filter = filter.filter(dsl::payment_method_subtype.eq_any(payment_method_subtypes));
        }
        if let Some(authentication_types) = authentication_type {
            filter = filter.filter(dsl::authentication_type.eq_any(authentication_types));
        }
        if let Some(merchant_connector_ids) = merchant_connector_id {
            filter = filter.filter(dsl::merchant_connector_id.eq_any(merchant_connector_ids));
        }
        if let Some(card_networks) = card_network {
            filter = filter.filter(dsl::card_network.eq_any(card_networks));
        }

        // TODO: Remove these logs after debugging the issue for delay in count query
        let start_time = std::time::Instant::now();
        router_env::logger::debug!("Executing count query start_time: {:?}", start_time);
        let result = conn
            .track_get_result::<<Self as HasTable>::Table, _, i64>(
                db_metrics::DatabaseOperation::Filter,
                filter,
            )
            .await
            .change_context(DatabaseError::Others)
            .attach_printable("Error filtering count of payments");

        let duration = start_time.elapsed();
        router_env::logger::debug!("Completed count query in {:?}", duration);

        result
    }

    #[cfg(feature = "v1")]
    #[allow(clippy::too_many_arguments)]
    pub async fn get_total_count_of_attempts(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        active_attempt_ids: &[String],
        connector: Option<Vec<String>>,
        payment_method: Option<Vec<enums::PaymentMethod>>,
        payment_method_type: Option<Vec<enums::PaymentMethodType>>,
        authentication_type: Option<Vec<enums::AuthenticationType>>,
        merchant_connector_id: Option<Vec<common_utils::id_type::MerchantConnectorAccountId>>,
        card_network: Option<Vec<enums::CardNetwork>>,
        card_discovery: Option<Vec<enums::CardDiscovery>>,
    ) -> StorageResult<i64> {
        use crate::backend::{BoxedPred, Predicate};

        let mut predicate: BoxedPred<<Self as HasTable>::Table> = dsl::processor_merchant_id
            .eq(processor_merchant_id.to_owned())
            .and(dsl::attempt_id.eq_any(active_attempt_ids.to_owned()))
            .boxed();

        if let Some(connector) = connector {
            predicate = predicate.and(dsl::connector.eq_any(connector)).boxed();
        }

        if let Some(payment_method) = payment_method {
            predicate = predicate
                .and(dsl::payment_method.eq_any(payment_method))
                .boxed();
        }
        if let Some(payment_method_type) = payment_method_type {
            predicate = predicate
                .and(dsl::payment_method_type.eq_any(payment_method_type))
                .boxed();
        }
        if let Some(authentication_type) = authentication_type {
            predicate = predicate
                .and(dsl::authentication_type.eq_any(authentication_type))
                .boxed();
        }
        if let Some(merchant_connector_id) = merchant_connector_id {
            predicate = predicate
                .and(dsl::merchant_connector_id.eq_any(merchant_connector_id))
                .boxed();
        }
        if let Some(card_network) = card_network {
            predicate = predicate
                .and(dsl::card_network.eq_any(card_network))
                .boxed();
        }
        if let Some(card_discovery) = card_discovery {
            predicate = predicate
                .and(dsl::card_discovery.eq_any(card_discovery))
                .boxed();
        }

        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            let count =
                crate::mongo::exec::count(conn, mongo, "payment_attempt", predicate.mongo_filter())
                    .await
                    .attach_printable("Error filtering count of payments")?;
            return i64::try_from(count)
                .change_context(DatabaseError::Others)
                .attach_printable("Payment count does not fit in an i64");
        }
        #[cfg(feature = "postgres")]
        {
            let filter = crate::list::into_boxed_list(<Self as HasTable>::table().count())
                .filter(predicate.into_pg());

            // TODO: Remove these logs after debugging the issue for delay in count query
            let start_time = std::time::Instant::now();
            router_env::logger::debug!("Executing count query start_time: {:?}", start_time);
            let result = conn
                .track_get_result::<<Self as HasTable>::Table, _, i64>(
                    db_metrics::DatabaseOperation::Filter,
                    filter,
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering count of payments");

            let duration = start_time.elapsed();
            router_env::logger::debug!("Completed count query in {:?}", duration);

            result
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}

#[cfg(feature = "v1")]
impl PaymentAttemptUpdate {
    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        source_payment_attempt: &PaymentAttempt,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<PaymentAttempt as HasTable>::Table, _, _>(
            conn,
            dsl::attempt_id
                .eq(source_payment_attempt.attempt_id.clone())
                .and(
                    dsl::processor_merchant_id
                        .eq(source_payment_attempt.processor_merchant_id.clone()),
                ),
            PaymentAttemptUpdateInternal::from(self)
                .populate_derived_fields(source_payment_attempt),
        )
        .await
        .attach_printable("Failed to generate update query for payment attempt")
    }
}

#[cfg(feature = "v2")]
impl PaymentAttemptUpdateInternal {
    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        id: common_utils::id_type::GlobalAttemptId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<PaymentAttempt as HasTable>::Table, _, _>(
            conn,
            dsl::id.eq(id),
            self,
        )
        .await
        .attach_printable("Failed to generate update query for payment attempt")
    }
}

/// One-column rows of the payment filter's `SELECT DISTINCT` queries on MongoDB.
#[cfg(all(feature = "v1", feature = "mongodb"))]
mod distinct {
    use crate::enums;

    #[derive(router_derive::MongoDocument)]
    pub(super) struct Connector {
        pub connector: Option<String>,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct Currency {
        pub currency: Option<enums::Currency>,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct PaymentMethod {
        pub payment_method: Option<enums::PaymentMethod>,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct PaymentMethodType {
        pub payment_method_type: Option<enums::PaymentMethodType>,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct AuthenticationType {
        pub authentication_type: Option<enums::AuthenticationType>,
    }
}
