use common_utils::{errors::CustomResult, id_type};
pub use diesel_models::revenue_recovery_payment_processor_token::{
    RevenueRecoveryPaymentProcessorToken, RevenueRecoveryPaymentProcessorTokenNew,
};
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::revenue_recovery::payment_processor_token::{
    LastTransactionDetails as DomainLastTransactionDetails,
    RevenueRecoveryPaymentProcessorToken as DomainRevenueRecoveryPaymentProcessorToken,
    RevenueRecoveryPaymentProcessorTokenNew as DomainRevenueRecoveryPaymentProcessorTokenNew,
};
use hyperswitch_masking::{ExposeInterface, Secret};
use router_env::instrument;

use crate::{
    connection, errors::StorageError, kv_router_store::KVRouterStore, DatabaseStore, MockDb,
    RouterStore,
};

/// The card a stored row holds, failing when the row's card details do not parse
fn token_from_row(
    row: RevenueRecoveryPaymentProcessorToken,
) -> CustomResult<DomainRevenueRecoveryPaymentProcessorToken, StorageError> {
    let payment_instrument_metadata = row
        .payment_instrument_metadata
        .map(|metadata| serde_json::from_value(metadata.expose()))
        .transpose()
        .change_context(StorageError::DeserializationFailed)
        .attach_printable("payment_instrument_metadata of a stored card does not parse")?;

    Ok(DomainRevenueRecoveryPaymentProcessorToken {
        merchant_id: row.merchant_id,
        payment_processor_customer_id: row.payment_processor_customer_id,
        payment_processor_token: row.payment_processor_token,
        payment_instrument_metadata,
        last_transaction_details: row.last_transaction_details.map(Into::into),
        is_default: row.is_default,
        created_at: row.created_at,
        modified_at: row.modified_at,
    })
}

/// The row that saves a card
fn row_from_new_token(
    token: DomainRevenueRecoveryPaymentProcessorTokenNew,
) -> CustomResult<RevenueRecoveryPaymentProcessorTokenNew, StorageError> {
    let payment_instrument_metadata = token
        .payment_instrument_metadata
        .map(serde_json::to_value)
        .transpose()
        .change_context(StorageError::SerializationFailed)
        .attach_printable("failed to serialize payment_instrument_metadata of a card")?
        .map(Secret::new);

    Ok(RevenueRecoveryPaymentProcessorTokenNew {
        merchant_id: token.merchant_id,
        payment_processor_customer_id: token.payment_processor_customer_id,
        payment_processor_token: token.payment_processor_token,
        payment_instrument_metadata,
        last_transaction_details: token.last_transaction_details.map(Into::into),
        created_at: token.created_at,
        modified_at: token.modified_at,
    })
}

/// Storage access for the cards of revenue recovery payment processor customers
#[async_trait::async_trait]
pub trait RevenueRecoveryPaymentProcessorTokenInterface: Send + Sync {
    type Error;

    /// The card stored under the merchant, payment processor customer and token (`None` when absent)
    async fn find_revenue_recovery_payment_processor_token(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, Self::Error>;

    /// All the cards stored for a payment processor customer of the merchant, failing when any
    /// of them does not parse
    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<DomainRevenueRecoveryPaymentProcessorToken>, Self::Error>;

    /// Inserts the cards, overwriting the stored ones but for `is_default` and `created_at`
    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        tokens: Vec<DomainRevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), Self::Error>;

    /// Sets the card's `modified_at` to now, and its last transaction to `last_transaction` unless the
    /// stored one is later, without reading the card first. `None` when no card is stored under
    /// the key.
    async fn update_revenue_recovery_payment_processor_token_last_transaction(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
        last_transaction: Option<DomainLastTransactionDetails>,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, Self::Error>;
}

#[async_trait::async_trait]
impl<T: DatabaseStore> RevenueRecoveryPaymentProcessorTokenInterface for RouterStore<T> {
    type Error = StorageError;

    #[instrument(skip_all)]
    async fn find_revenue_recovery_payment_processor_token(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;
        let row = RevenueRecoveryPaymentProcessorToken::find_optional_by_merchant_id_payment_processor_customer_id_payment_processor_token(
            &conn,
            merchant_id,
            payment_processor_customer_id,
            payment_processor_token,
        )
        .await
        .map_err(|error| report!(StorageError::from(error)))?;

        row.map(token_from_row).transpose()
    }

    #[instrument(skip_all)]
    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;
        let rows =
            RevenueRecoveryPaymentProcessorToken::list_by_merchant_id_payment_processor_customer_id(
                &conn,
                merchant_id,
                payment_processor_customer_id,
            )
            .await
            .map_err(|error| report!(StorageError::from(error)))?;

        rows.into_iter().map(token_from_row).collect()
    }

    #[instrument(skip_all)]
    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        tokens: Vec<DomainRevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), StorageError> {
        let rows = tokens
            .into_iter()
            .map(row_from_new_token)
            .collect::<CustomResult<Vec<_>, StorageError>>()?;
        let conn = connection::pg_connection_write(self).await?;

        RevenueRecoveryPaymentProcessorTokenNew::upsert_all(&conn, rows)
            .await
            .map_err(|error| report!(StorageError::from(error)))
    }

    #[instrument(skip_all)]
    async fn update_revenue_recovery_payment_processor_token_last_transaction(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
        last_transaction: Option<DomainLastTransactionDetails>,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        let conn = connection::pg_connection_write(self).await?;
        let updated_row = RevenueRecoveryPaymentProcessorToken::update_last_transaction_details_by_merchant_id_payment_processor_customer_id_payment_processor_token(
            &conn,
            merchant_id,
            payment_processor_customer_id,
            payment_processor_token,
            last_transaction.map(Into::into),
        )
        .await
        .map_err(|error| report!(StorageError::from(error)))?;

        updated_row.map(token_from_row).transpose()
    }
}

#[async_trait::async_trait]
impl<T: DatabaseStore> RevenueRecoveryPaymentProcessorTokenInterface for KVRouterStore<T> {
    type Error = StorageError;

    #[instrument(skip_all)]
    async fn find_revenue_recovery_payment_processor_token(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        self.router_store
            .find_revenue_recovery_payment_processor_token(
                merchant_id,
                payment_processor_customer_id,
                payment_processor_token,
            )
            .await
    }

    #[instrument(skip_all)]
    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        self.router_store
            .list_revenue_recovery_payment_processor_tokens(
                merchant_id,
                payment_processor_customer_id,
            )
            .await
    }

    #[instrument(skip_all)]
    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        tokens: Vec<DomainRevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), StorageError> {
        self.router_store
            .upsert_revenue_recovery_payment_processor_tokens(tokens)
            .await
    }

    #[instrument(skip_all)]
    async fn update_revenue_recovery_payment_processor_token_last_transaction(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
        payment_processor_token: &str,
        last_transaction: Option<DomainLastTransactionDetails>,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        self.router_store
            .update_revenue_recovery_payment_processor_token_last_transaction(
                merchant_id,
                payment_processor_customer_id,
                payment_processor_token,
                last_transaction,
            )
            .await
    }
}

#[async_trait::async_trait]
impl RevenueRecoveryPaymentProcessorTokenInterface for MockDb {
    type Error = StorageError;

    async fn find_revenue_recovery_payment_processor_token(
        &self,
        _merchant_id: &id_type::MerchantId,
        _payment_processor_customer_id: &str,
        _payment_processor_token: &str,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        Err(StorageError::MockDbError)?
    }

    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        _merchant_id: &id_type::MerchantId,
        _payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        Err(StorageError::MockDbError)?
    }

    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        _tokens: Vec<DomainRevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), StorageError> {
        Err(StorageError::MockDbError)?
    }

    async fn update_revenue_recovery_payment_processor_token_last_transaction(
        &self,
        _merchant_id: &id_type::MerchantId,
        _payment_processor_customer_id: &str,
        _payment_processor_token: &str,
        _last_transaction: Option<DomainLastTransactionDetails>,
    ) -> CustomResult<Option<DomainRevenueRecoveryPaymentProcessorToken>, StorageError> {
        Err(StorageError::MockDbError)?
    }
}
