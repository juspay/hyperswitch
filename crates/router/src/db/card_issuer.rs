#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::id_type;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_domain_models::card_issuer::CardIssuersInterface;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use router_env::instrument;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::{
    core::errors, core::errors::CustomResult, db::kafka_store::KafkaStore, types::storage,
};

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl CardIssuersInterface for KafkaStore {
    type Error = errors::StorageError;

    #[instrument(skip_all)]
    async fn insert_card_issuer(
        &self,
        new: storage::NewCardIssuer,
    ) -> CustomResult<storage::CardIssuer, errors::StorageError> {
        self.diesel_store.insert_card_issuer(new).await
    }

    #[instrument(skip_all)]
    async fn update_card_issuer(
        &self,
        id: id_type::CardIssuerId,
        update: storage::UpdateCardIssuer,
    ) -> CustomResult<storage::CardIssuer, errors::StorageError> {
        self.diesel_store.update_card_issuer(id, update).await
    }

    #[instrument(skip_all)]
    async fn delete_card_issuer(
        &self,
        id: id_type::CardIssuerId,
    ) -> CustomResult<bool, errors::StorageError> {
        self.diesel_store.delete_card_issuer(id).await
    }

    #[instrument(skip_all)]
    async fn list_card_issuers(
        &self,
        limit: i64,
    ) -> CustomResult<Vec<storage::CardIssuerListItem>, errors::StorageError> {
        self.diesel_store.list_card_issuers(limit).await
    }

    #[instrument(skip_all)]
    async fn get_card_issuers_by_ids(
        &self,
        ids: Vec<id_type::CardIssuerId>,
    ) -> CustomResult<Vec<storage::CardIssuer>, errors::StorageError> {
        self.diesel_store.get_card_issuers_by_ids(ids).await
    }
}
