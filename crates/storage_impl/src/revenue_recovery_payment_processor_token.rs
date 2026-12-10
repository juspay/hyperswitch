use common_utils::{errors::CustomResult, id_type};
pub use diesel_models::revenue_recovery_payment_processor_token::{
    RevenueRecoveryPaymentProcessorToken, RevenueRecoveryPaymentProcessorTokenNew,
};
use error_stack::report;
use router_env::instrument;

use crate::{
    connection, errors::StorageError, kv_router_store::KVRouterStore, DatabaseStore, MockDb,
    RouterStore,
};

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
    ) -> CustomResult<Option<RevenueRecoveryPaymentProcessorToken>, Self::Error>;

    /// All the cards stored for a payment processor customer of the merchant
    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<RevenueRecoveryPaymentProcessorToken>, Self::Error>;

    /// Inserts the cards, overwriting the stored ones but for `is_default` and `created_at`
    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        tokens: Vec<RevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), Self::Error>;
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
    ) -> CustomResult<Option<RevenueRecoveryPaymentProcessorToken>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;
        RevenueRecoveryPaymentProcessorToken::find_by_key(
            &conn,
            merchant_id,
            payment_processor_customer_id,
            payment_processor_token,
        )
        .await
        .map_err(|error| report!(StorageError::from(error)))
    }

    #[instrument(skip_all)]
    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        merchant_id: &id_type::MerchantId,
        payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<RevenueRecoveryPaymentProcessorToken>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;
        RevenueRecoveryPaymentProcessorToken::list_by_merchant_id_payment_processor_customer_id(
            &conn,
            merchant_id,
            payment_processor_customer_id,
        )
        .await
        .map_err(|error| report!(StorageError::from(error)))
    }

    #[instrument(skip_all)]
    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        tokens: Vec<RevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), StorageError> {
        let conn = connection::pg_connection_write(self).await?;
        RevenueRecoveryPaymentProcessorTokenNew::upsert_all(&conn, tokens)
            .await
            .map_err(|error| report!(StorageError::from(error)))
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
    ) -> CustomResult<Option<RevenueRecoveryPaymentProcessorToken>, StorageError> {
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
    ) -> CustomResult<Vec<RevenueRecoveryPaymentProcessorToken>, StorageError> {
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
        tokens: Vec<RevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), StorageError> {
        self.router_store
            .upsert_revenue_recovery_payment_processor_tokens(tokens)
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
    ) -> CustomResult<Option<RevenueRecoveryPaymentProcessorToken>, StorageError> {
        Err(StorageError::MockDbError)?
    }

    async fn list_revenue_recovery_payment_processor_tokens(
        &self,
        _merchant_id: &id_type::MerchantId,
        _payment_processor_customer_id: &str,
    ) -> CustomResult<Vec<RevenueRecoveryPaymentProcessorToken>, StorageError> {
        Err(StorageError::MockDbError)?
    }

    async fn upsert_revenue_recovery_payment_processor_tokens(
        &self,
        _tokens: Vec<RevenueRecoveryPaymentProcessorTokenNew>,
    ) -> CustomResult<(), StorageError> {
        Err(StorageError::MockDbError)?
    }
}
