use common_utils::id_type;
use diesel::{
    associations::HasTable, upsert::excluded, BoolExpressionMethods, ExpressionMethods, QueryDsl,
};
use error_stack::{report, ResultExt};

use super::generics::{self, db_metrics::DatabaseOperation};
use crate::{
    errors,
    revenue_recovery_payment_processor_token::{
        RevenueRecoveryPaymentProcessorToken, RevenueRecoveryPaymentProcessorTokenNew,
        RevenueRecoveryPaymentProcessorTokenUpdateInternal,
    },
    schema_v2::revenue_recovery_payment_processor_token::dsl,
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
                    dsl::merchant_id,
                    dsl::payment_processor_customer_id,
                    dsl::payment_processor_token,
                ))
                .do_update()
                .set((
                    dsl::payment_instrument_metadata.eq(excluded(dsl::payment_instrument_metadata)),
                    dsl::last_transaction_details.eq(excluded(dsl::last_transaction_details)),
                    dsl::modified_at.eq(excluded(dsl::modified_at)),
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

    /// Updates the card's fields as `token_update` sets them, returning the stored card
    pub async fn update_by_merchant_id_payment_processor_customer_id_payment_processor_token(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
        token_update: RevenueRecoveryPaymentProcessorTokenUpdateInternal,
    ) -> StorageResult<Self> {
        generics::generic_update_with_results::<<Self as HasTable>::Table, _, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(
                    dsl::payment_processor_customer_id.eq(payment_processor_customer_id.to_owned()),
                )
                .and(dsl::payment_processor_token.eq(payment_processor_token.to_owned())),
            token_update,
        )
        .await?
        .first()
        .cloned()
        .ok_or_else(|| {
            report!(errors::DatabaseError::NotFound)
                .attach_printable("Error while updating the payment processor token")
        })
    }
}
