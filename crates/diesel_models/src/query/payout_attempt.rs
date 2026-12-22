use std::collections::HashSet;

#[cfg(feature = "postgres")]
use diesel::query_dsl::methods::{DistinctDsl, FilterDsl, SelectDsl};
use error_stack::report;
#[cfg(feature = "postgres")]
use error_stack::ResultExt;

use super::generics;
#[cfg(feature = "postgres")]
use super::generics::db_metrics::DatabaseOperation;
#[cfg(feature = "kv_store")]
use crate::kv;
use crate::{
    backend::{
        schema::{payout_attempt::dsl, payouts::dsl as payout_dsl},
        HasTable, Table,
    },
    enums,
    errors::DatabaseError,
    payout_attempt::{
        PayoutAttempt, PayoutAttemptNew, PayoutAttemptUpdate, PayoutAttemptUpdateInternal,
    },
    DatabaseConnectionWithContext, Payouts, StorageResult,
};

impl PayoutAttemptNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<PayoutAttempt> {
        generics::generic_insert(conn, self).await
    }

    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for payout attempt")
    }
}

impl PayoutAttempt {
    pub async fn update_with_attempt_id(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payout_attempt_update: PayoutAttemptUpdate,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::payout_attempt_id
                .eq(self.payout_attempt_id.to_owned())
                .and(dsl::merchant_id.eq(self.merchant_id.to_owned())),
            PayoutAttemptUpdateInternal::from(payout_attempt_update),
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

    pub async fn find_by_merchant_id_payout_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_id: &common_utils::id_type::PayoutId,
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
                .and(dsl::payout_id.eq(payout_id.to_owned())),
            None,
            None,
            None,
        )
        .await
    }

    pub async fn find_by_merchant_id_payout_id_payout_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_id: &common_utils::id_type::PayoutId,
        payout_attempt_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_id.eq(payout_id.to_owned()))
                .and(dsl::payout_attempt_id.eq(payout_attempt_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_merchant_id_payout_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_attempt_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_attempt_id.eq(payout_attempt_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_merchant_id_connector_payout_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        connector_payout_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::connector_payout_id.eq(connector_payout_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_merchant_id_merchant_order_reference_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id_input: &common_utils::id_type::MerchantId,
        merchant_order_reference_id_input: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id.eq(merchant_id_input.to_owned()).and(
                dsl::merchant_order_reference_id.eq(merchant_order_reference_id_input.to_owned()),
            ),
        )
        .await
    }

    pub async fn update_by_merchant_id_payout_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_id: &common_utils::id_type::PayoutId,
        payout: PayoutAttemptUpdate,
    ) -> StorageResult<Self> {
        Box::pin(generics::generic_update_with_results::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_id.eq(payout_id.to_owned())),
            PayoutAttemptUpdateInternal::from(payout),
        ))
        .await?
        .first()
        .cloned()
        .ok_or_else(|| {
            report!(DatabaseError::NotFound).attach_printable("Error while updating payout")
        })
    }

    pub async fn update_by_merchant_id_payout_attempt_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_attempt_id: &str,
        payout: PayoutAttemptUpdate,
    ) -> StorageResult<Self> {
        Box::pin(generics::generic_update_with_results::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_attempt_id.eq(payout_attempt_id.to_owned())),
            PayoutAttemptUpdateInternal::from(payout),
        ))
        .await?
        .first()
        .cloned()
        .ok_or_else(|| {
            report!(DatabaseError::NotFound).attach_printable("Error while updating payout")
        })
    }

    pub async fn get_filters_for_payouts(
        conn: &DatabaseConnectionWithContext<'_>,
        payouts: &[Payouts],
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<(
        Vec<String>,
        Vec<enums::Currency>,
        Vec<enums::PayoutStatus>,
        Vec<enums::PayoutType>,
    )> {
        let active_attempt_ids = payouts
            .iter()
            .map(|payout| {
                format!(
                    "{}_{}",
                    payout.payout_id.get_string_repr(),
                    payout.attempt_count.clone()
                )
            })
            .collect::<Vec<String>>();

        let active_payout_ids = payouts
            .iter()
            .map(|payout| payout.payout_id.to_owned())
            .collect::<Vec<common_utils::id_type::PayoutId>>();

        let payout_status: Vec<enums::PayoutStatus> = payouts
            .iter()
            .map(|payout| payout.status)
            .collect::<HashSet<enums::PayoutStatus>>()
            .into_iter()
            .collect();

        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::backend::Predicate;

            let attempts = dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_attempt_id.eq_any(active_attempt_ids));
            let payouts = payout_dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(payout_dsl::payout_id.eq_any(active_payout_ids));
            let connector = crate::mongo::exec::distinct::<distinct::Connector>(
                conn,
                mongo,
                "payout_attempt",
                attempts.mongo_filter(),
                "connector",
            )
            .await?;
            let currency = crate::mongo::exec::distinct::<distinct::DestinationCurrency>(
                conn,
                mongo,
                "payouts",
                payouts.mongo_filter(),
                "destination_currency",
            )
            .await?;
            let payout_type = crate::mongo::exec::distinct::<distinct::PayoutType>(
                conn,
                mongo,
                "payouts",
                payouts.mongo_filter(),
                "payout_type",
            )
            .await?;
            return Ok((
                connector
                    .into_iter()
                    .filter_map(|row| row.connector)
                    .collect(),
                currency
                    .into_iter()
                    .map(|row| row.destination_currency)
                    .collect(),
                payout_status,
                payout_type
                    .into_iter()
                    .filter_map(|row| row.payout_type)
                    .collect(),
            ));
        }
        #[cfg(feature = "postgres")]
        {
            let filter = <Self as HasTable>::table()
                .filter(dsl::merchant_id.eq(merchant_id.to_owned()))
                .filter(dsl::payout_attempt_id.eq_any(active_attempt_ids));

            let payouts_filter = <Payouts as HasTable>::table()
                .filter(payout_dsl::merchant_id.eq(merchant_id.to_owned()))
                .filter(payout_dsl::payout_id.eq_any(active_payout_ids));

            let filter_connector = conn
                .track_get_results::<<Self as HasTable>::Table, _, Option<String>>(
                    DatabaseOperation::Filter,
                    filter.clone().select(dsl::connector).distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by connector")?
                .into_iter()
                .flatten()
                .collect::<Vec<String>>();

            let filter_currency = conn
                .track_get_results::<<Payouts as HasTable>::Table, _, enums::Currency>(
                    DatabaseOperation::Filter,
                    payouts_filter
                        .clone()
                        .select(payout_dsl::destination_currency)
                        .distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by currency")?
                .into_iter()
                .collect::<Vec<enums::Currency>>();

            let filter_payout_method = conn
                .track_get_results::<<Payouts as HasTable>::Table, _, Option<enums::PayoutType>>(
                    DatabaseOperation::Filter,
                    payouts_filter
                        .clone()
                        .select(payout_dsl::payout_type)
                        .distinct(),
                )
                .await
                .change_context(DatabaseError::Others)
                .attach_printable("Error filtering records by payout type")?
                .into_iter()
                .flatten()
                .collect::<Vec<enums::PayoutType>>();

            Ok((
                filter_connector,
                filter_currency,
                payout_status,
                filter_payout_method,
            ))
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}

impl PayoutAttemptUpdate {
    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        payout_attempt_id: String,
        merchant_id: common_utils::id_type::MerchantId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<PayoutAttempt as HasTable>::Table, _, _>(
            conn,
            dsl::payout_attempt_id
                .eq(payout_attempt_id)
                .and(dsl::merchant_id.eq(merchant_id)),
            PayoutAttemptUpdateInternal::from(self),
        )
        .await
        .attach_printable("Failed to generate update query for payout attempt")
    }
}

/// One-column rows of the payout filter's `SELECT DISTINCT` queries on MongoDB.
#[cfg(feature = "mongodb")]
mod distinct {
    use crate::enums;

    #[derive(router_derive::MongoDocument)]
    pub(super) struct Connector {
        pub connector: Option<String>,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct DestinationCurrency {
        pub destination_currency: enums::Currency,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct PayoutType {
        pub payout_type: Option<enums::PayoutType>,
    }
}
