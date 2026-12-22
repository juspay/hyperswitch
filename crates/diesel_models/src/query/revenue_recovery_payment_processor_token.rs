use common_utils::id_type;
#[cfg(feature = "postgres")]
use diesel::{upsert::excluded, ExpressionMethods, QueryDsl};
use error_stack::ResultExt;

use super::generics::{self, db_metrics::DatabaseOperation};
use crate::{
    backend::{schema_v2::revenue_recovery_payment_processor_token::dsl, HasTable},
    errors,
    revenue_recovery_payment_processor_token::{
        RevenueRecoveryPaymentProcessorToken, RevenueRecoveryPaymentProcessorTokenNew,
    },
    DatabaseConnectionWithContext, StorageResult,
};

impl RevenueRecoveryPaymentProcessorTokenNew {
    /// Inserts the cards, overwriting the stored ones but for `is_default` and `created_at`
    pub async fn upsert_all(
        conn: &DatabaseConnectionWithContext<'_>,
        tokens: Vec<Self>,
    ) -> StorageResult<()> {
        let query =
            diesel::insert_into(<RevenueRecoveryPaymentProcessorToken as HasTable>::table())
                .values(tokens)
                .on_conflict((
                    dsl::merchant_id.pg(),
                    dsl::payment_processor_customer_id.pg(),
                    dsl::payment_processor_token.pg(),
                ))
                .do_update()
                .set((
                    dsl::payment_instrument_metadata
                        .pg()
                        .eq(excluded(dsl::payment_instrument_metadata.pg())),
                    dsl::last_transaction_details
                        .pg()
                        .eq(excluded(dsl::last_transaction_details.pg())),
                    dsl::modified_at.pg().eq(excluded(dsl::modified_at.pg())),
                ));

        conn.track_execute::<<RevenueRecoveryPaymentProcessorToken as HasTable>::Table, _>(
            DatabaseOperation::Insert,
            query,
        )
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("error upserting revenue_recovery_payment_processor_token rows")
        .map(|_| ())
    }
}

impl RevenueRecoveryPaymentProcessorToken {
    /// The card stored under the merchant, payment processor customer and token, if any
    pub async fn find_optional_by_merchant_id_payment_processor_customer_id_payment_processor_token(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(
                    dsl::payment_processor_customer_id.eq(payment_processor_customer_id.to_owned()),
                )
                .and(dsl::payment_processor_token.eq(payment_processor_token.to_owned())),
        )
        .await
    }

    /// All the cards stored for a payment processor customer of the merchant
    pub async fn list_by_merchant_id_payment_processor_customer_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
    ) -> StorageResult<Vec<Self>> {
        conn.track_get_results::<<Self as HasTable>::Table, _, Self>(
            DatabaseOperation::Filter,
            <Self as HasTable>::table()
                .filter(dsl::merchant_id.eq(merchant_id.to_owned()))
                .filter(
                    dsl::payment_processor_customer_id.eq(payment_processor_customer_id.to_owned()),
                ),
        )
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("error listing revenue_recovery_payment_processor_token rows")
    }
}
