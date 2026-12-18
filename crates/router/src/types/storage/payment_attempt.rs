use common_utils::{id_type, types::MinorUnit};
use diesel_models::{capture::CaptureNew, enums};
use error_stack::ResultExt;
pub use hyperswitch_domain_models::payments::payment_attempt::{
    PaymentAttempt, PaymentAttemptUpdate,
};

use crate::{
    core::errors, errors::RouterResult, types::transformers::ForeignFrom, utils::OptionExt,
};

/// IDs-only tracking data for `SavePaymentMethodAttemptUpdateWorkflow`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SavePaymentMethodAttemptUpdateTrackingData {
    pub attempt_id: String,
    pub payment_id: id_type::PaymentId,
    pub processor_merchant_id: id_type::MerchantId,
    pub payment_method_id: String,
    pub updated_by: String,
}

pub trait PaymentAttemptExt {
    fn make_new_capture(
        &self,
        capture_amount: MinorUnit,
        capture_status: enums::CaptureStatus,
        feature_metadata: Option<common_types::payments::CaptureFeatureMetadata>,
    ) -> RouterResult<CaptureNew>;

    fn get_next_capture_id(&self) -> String;
    fn get_total_amount(&self) -> MinorUnit;
    fn get_surcharge_details(&self) -> Option<api_models::payments::RequestSurchargeDetails>;
}

impl PaymentAttemptExt for PaymentAttempt {
    #[cfg(feature = "v2")]
    fn make_new_capture(
        &self,
        capture_amount: MinorUnit,
        capture_status: enums::CaptureStatus,
        feature_metadata: Option<common_types::payments::CaptureFeatureMetadata>,
    ) -> RouterResult<CaptureNew> {
        todo!()
    }

    #[cfg(feature = "v1")]
    fn make_new_capture(
        &self,
        capture_amount: MinorUnit,
        capture_status: enums::CaptureStatus,
        feature_metadata: Option<common_types::payments::CaptureFeatureMetadata>,
    ) -> RouterResult<CaptureNew> {
        let capture_sequence = self.multiple_capture_count.unwrap_or_default() + 1;
        let now = common_utils::date_time::now();
        Ok(CaptureNew {
            payment_id: self.payment_id.clone(),
            merchant_id: self.merchant_id.clone(),
            capture_id: self.get_next_capture_id(),
            status: capture_status,
            amount: capture_amount,
            currency: self.currency,
            connector: self
                .connector
                .clone()
                .get_required_value("connector")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "connector field is required in payment_attempt to create a capture",
                )?,
            error_message: None,
            tax_amount: None,
            created_at: now,
            modified_at: now,
            error_code: None,
            error_reason: None,
            authorized_attempt_id: self.attempt_id.clone(),
            capture_sequence,
            connector_capture_id: None,
            connector_response_reference_id: None,
            processor_capture_data: None,
            feature_metadata,
            // Below fields are deprecated. Please add any new fields above this line.
            connector_capture_data: None,
        })
    }

    #[cfg(feature = "v1")]
    fn get_next_capture_id(&self) -> String {
        let next_sequence_number = self.multiple_capture_count.unwrap_or_default() + 1;
        format!("{}_{}", self.attempt_id.clone(), next_sequence_number)
    }

    #[cfg(feature = "v2")]
    fn get_next_capture_id(&self) -> String {
        todo!()
    }

    #[cfg(feature = "v1")]
    fn get_surcharge_details(&self) -> Option<api_models::payments::RequestSurchargeDetails> {
        self.net_amount
            .get_surcharge_amount()
            .map(
                |surcharge_amount| api_models::payments::RequestSurchargeDetails {
                    surcharge_amount,
                    tax_amount: self.net_amount.get_tax_on_surcharge(),
                    surcharge_percentage: self
                        .external_surcharge_details
                        .as_ref()
                        .and_then(|details| details.surcharge_percentage_as_f64()),
                },
            )
    }

    #[cfg(feature = "v2")]
    fn get_surcharge_details(&self) -> Option<api_models::payments::RequestSurchargeDetails> {
        todo!()
    }

    #[cfg(feature = "v1")]
    fn get_total_amount(&self) -> MinorUnit {
        self.net_amount.get_total_amount()
    }

    #[cfg(feature = "v2")]
    fn get_total_amount(&self) -> MinorUnit {
        todo!()
    }
}

pub trait AttemptStatusExt {
    fn maps_to_intent_status(self, intent_status: enums::IntentStatus) -> bool;
}

impl AttemptStatusExt for enums::AttemptStatus {
    fn maps_to_intent_status(self, intent_status: enums::IntentStatus) -> bool {
        enums::IntentStatus::foreign_from(self) == intent_status
    }
}

#[cfg(test)]
#[cfg(all(
    feature = "v1", // Ignoring tests for v2 since they aren't actively running
    feature = "dummy_connector"
))]
mod tests {
    use std::sync::Arc;

    use hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt;
    use tokio::sync::oneshot;

    use crate::{
        configs::settings::Settings,
        db::StorageImpl,
        routes, services,
        types::{self, domain},
    };

    async fn create_single_connection_test_session() -> routes::SessionState {
        // Set pool size to 1 and minimum idle connection size to 0
        std::env::set_var("ROUTER__MASTER_DATABASE__POOL_SIZE", "1");
        std::env::set_var("ROUTER__MASTER_DATABASE__MIN_IDLE", "0");
        std::env::set_var("ROUTER__REPLICA_DATABASE__POOL_SIZE", "1");
        std::env::set_var("ROUTER__REPLICA_DATABASE__MIN_IDLE", "0");

        let conf = Settings::new().expect("invalid settings");
        let tx: oneshot::Sender<()> = oneshot::channel().0;
        let api_client = Box::new(services::MockApiClient);
        let app_state = Arc::new(
            Box::pin(routes::AppState::with_storage(
                conf,
                StorageImpl::PostgresqlTest,
                tx,
                api_client,
                env!("CARGO_PKG_NAME"),
            ))
            .await,
        );
        let tenant_id = app_state
            .conf
            .multitenancy
            .get_tenant_ids()
            .first()
            .unwrap()
            .clone();
        app_state
            .get_session_state(&tenant_id, None, || ())
            .unwrap()
    }

    #[tokio::test]
    async fn test_payment_attempt_insert() {
        let state = create_single_connection_test_session().await;
        let payment_id =
            common_utils::id_type::PaymentId::generate_test_payment_id_for_sample_data();
        let current_time = common_utils::date_time::now();
        let connector = types::Connector::DummyConnector1.to_string();
        let merchant_id = common_utils::id_type::MerchantId::default();
        let payment_attempt = PaymentAttempt {
            payment_id: payment_id.clone(),
            connector: Some(connector),
            account_information: None,
            created_at: current_time,
            modified_at: current_time,
            merchant_id: merchant_id.clone(),
            attempt_id: Default::default(),
            status: Default::default(),
            net_amount: Default::default(),
            currency: Default::default(),
            save_to_locker: Default::default(),
            error_message: Default::default(),
            offer_amount: Default::default(),
            applied_offer_details: Default::default(),
            applied_overrides: Default::default(),
            payment_method_id: Default::default(),
            payment_method: Default::default(),
            capture_method: Default::default(),
            capture_on: Default::default(),
            confirm: Default::default(),
            authentication_type: Default::default(),
            last_synced: Default::default(),
            cancellation_reason: Default::default(),
            amount_to_capture: Default::default(),
            mandate_id: Default::default(),
            browser_info: Default::default(),
            payment_token: Default::default(),
            error_code: Default::default(),
            connector_metadata: Default::default(),
            payment_experience: Default::default(),
            payment_method_type: Default::default(),
            payment_method_data: Default::default(),
            business_sub_label: Default::default(),
            straight_through_algorithm: Default::default(),
            preprocessing_step_id: Default::default(),
            mandate_details: Default::default(),
            error_reason: Default::default(),
            connector_response_reference_id: Default::default(),
            multiple_capture_count: Default::default(),
            amount_capturable: Default::default(),
            updated_by: Default::default(),
            authentication_data: Default::default(),
            encoded_data: Default::default(),
            merchant_connector_id: Default::default(),
            unified_code: Default::default(),
            unified_message: Default::default(),
            external_three_ds_authentication_attempted: Default::default(),
            external_threeds_authentication_type: Default::default(),
            authentication_connector: Default::default(),
            authentication_id: Default::default(),
            mandate_data: Default::default(),
            payment_method_billing_address_id: Default::default(),
            fingerprint_id: Default::default(),
            fingerprint_type: Default::default(),
            client_source: Default::default(),
            client_version: Default::default(),
            customer_acceptance: Default::default(),
            profile_id: common_utils::generate_profile_id_of_default_length(),
            organization_id: Default::default(),
            connector_mandate_detail: Default::default(),
            request_extended_authorization: Default::default(),
            extended_authorization_applied: Default::default(),
            extended_authorization_last_applied_at: Default::default(),
            capture_before: Default::default(),
            card_discovery: Default::default(),
            processor_merchant_id: Default::default(),
            created_by: None,
            setup_future_usage_applied: Default::default(),
            routing_approach: Default::default(),
            connector_request_reference_id: Default::default(),
            network_transaction_id: Default::default(),
            network_transaction_link_id: Default::default(),
            network_details: Default::default(),
            is_stored_credential: None,
            authorized_amount: Default::default(),
            tokenization: Default::default(),
            charge_id: Default::default(),
            charges: Default::default(),
            issuer_error_code: Default::default(),
            issuer_error_message: Default::default(),
            debit_routing_savings: Default::default(),
            is_overcapture_enabled: Default::default(),
            connector_transaction_id: Default::default(),
            encrypted_payment_method_data: Default::default(),
            error_details: Default::default(),
            retry_type: Default::default(),
            installment_data: Default::default(),
            external_surcharge_details: Default::default(),
            sender_payment_instrument_id: Default::default(),
            payment_account_reference: Default::default(),
            active_frm_id: Default::default(),
        };

        let store = state.store.as_ref();
        let key_store_master_key = store.get_master_key().to_vec().into();
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
            .await
            .unwrap();
        let processor_key_store = domain::ProcessorKeyStore::from_untagged(key_store);
        let response = store
            .insert_payment_attempt(
                payment_attempt,
                domain::ProcessorStorageScheme::postgres_only(),
                &processor_key_store,
            )
            .await
            .unwrap();
        eprintln!("{response:?}");

        assert_eq!(response.payment_id, payment_id.clone());
    }

    #[tokio::test]
    /// Example of unit test
    /// Kind of test: state-based testing
    async fn test_find_payment_attempt() {
        let state = create_single_connection_test_session().await;
        let current_time = common_utils::date_time::now();
        let payment_id =
            common_utils::id_type::PaymentId::generate_test_payment_id_for_sample_data();
        let attempt_id = common_utils::generate_uuid_v4().to_string();
        let merchant_id = common_utils::id_type::MerchantId::new_from_unix_timestamp();
        let connector = types::Connector::DummyConnector1.to_string();

        let payment_attempt = PaymentAttempt {
            payment_id: payment_id.clone(),
            merchant_id: merchant_id.clone(),
            connector: Some(connector),
            account_information: None,
            created_at: current_time,
            modified_at: current_time,
            attempt_id: attempt_id.clone(),
            status: Default::default(),
            net_amount: Default::default(),
            currency: Default::default(),
            save_to_locker: Default::default(),
            error_message: Default::default(),
            offer_amount: Default::default(),
            applied_offer_details: Default::default(),
            applied_overrides: Default::default(),
            payment_method_id: Default::default(),
            payment_method: Default::default(),
            capture_method: Default::default(),
            capture_on: Default::default(),
            confirm: Default::default(),
            authentication_type: Default::default(),
            last_synced: Default::default(),
            cancellation_reason: Default::default(),
            amount_to_capture: Default::default(),
            mandate_id: Default::default(),
            browser_info: Default::default(),
            payment_token: Default::default(),
            error_code: Default::default(),
            connector_metadata: Default::default(),
            payment_experience: Default::default(),
            payment_method_type: Default::default(),
            payment_method_data: Default::default(),
            business_sub_label: Default::default(),
            straight_through_algorithm: Default::default(),
            preprocessing_step_id: Default::default(),
            mandate_details: Default::default(),
            error_reason: Default::default(),
            connector_response_reference_id: Default::default(),
            multiple_capture_count: Default::default(),
            amount_capturable: Default::default(),
            updated_by: Default::default(),
            authentication_data: Default::default(),
            encoded_data: Default::default(),
            merchant_connector_id: Default::default(),
            unified_code: Default::default(),
            unified_message: Default::default(),
            external_three_ds_authentication_attempted: Default::default(),
            external_threeds_authentication_type: Default::default(),
            authentication_connector: Default::default(),
            authentication_id: Default::default(),
            mandate_data: Default::default(),
            payment_method_billing_address_id: Default::default(),
            fingerprint_id: Default::default(),
            fingerprint_type: Default::default(),
            client_source: Default::default(),
            client_version: Default::default(),
            customer_acceptance: Default::default(),
            profile_id: common_utils::generate_profile_id_of_default_length(),
            organization_id: Default::default(),
            connector_mandate_detail: Default::default(),
            request_extended_authorization: Default::default(),
            extended_authorization_applied: Default::default(),
            extended_authorization_last_applied_at: Default::default(),
            capture_before: Default::default(),
            card_discovery: Default::default(),
            processor_merchant_id: Default::default(),
            created_by: None,
            setup_future_usage_applied: Default::default(),
            routing_approach: Default::default(),
            connector_request_reference_id: Default::default(),
            network_transaction_id: Default::default(),
            network_transaction_link_id: Default::default(),
            network_details: Default::default(),
            is_stored_credential: Default::default(),
            authorized_amount: Default::default(),
            tokenization: Default::default(),
            charge_id: Default::default(),
            charges: Default::default(),
            issuer_error_code: Default::default(),
            issuer_error_message: Default::default(),
            debit_routing_savings: Default::default(),
            is_overcapture_enabled: Default::default(),
            connector_transaction_id: Default::default(),
            encrypted_payment_method_data: Default::default(),
            error_details: Default::default(),
            retry_type: Default::default(),
            installment_data: Default::default(),
            external_surcharge_details: Default::default(),
            sender_payment_instrument_id: Default::default(),
            payment_account_reference: Default::default(),
            active_frm_id: Default::default(),
        };
        let store = state.store.as_ref();
        let key_store_master_key = store.get_master_key().to_vec().into();
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
            .await
            .unwrap();
        let processor_key_store = domain::ProcessorKeyStore::from_untagged(key_store);
        store
            .insert_payment_attempt(
                payment_attempt,
                domain::ProcessorStorageScheme::postgres_only(),
                &processor_key_store,
            )
            .await
            .unwrap();

        let response = store
            .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                &payment_id,
                &domain::ProcessorMerchantId::from(merchant_id),
                &attempt_id,
                domain::ProcessorStorageScheme::postgres_only(),
                &processor_key_store,
            )
            .await
            .unwrap();

        eprintln!("{response:?}");

        assert_eq!(response.payment_id, payment_id);
    }

    #[tokio::test]
    /// Example of unit test
    /// Kind of test: state-based testing
    async fn test_payment_attempt_mandate_field() {
        let state = create_single_connection_test_session().await;
        let uuid = common_utils::generate_uuid_v4().to_string();
        let merchant_id =
            common_utils::id_type::MerchantId::try_from(std::borrow::Cow::from("merchant1"))
                .unwrap();

        let payment_id =
            common_utils::id_type::PaymentId::generate_test_payment_id_for_sample_data();
        let current_time = common_utils::date_time::now();
        let connector = types::Connector::DummyConnector1.to_string();

        let payment_attempt = PaymentAttempt {
            payment_id: payment_id.clone(),
            merchant_id: merchant_id.clone(),
            connector: Some(connector),
            account_information: None,
            created_at: current_time,
            modified_at: current_time,
            mandate_id: Some("man_121212".to_string()),
            attempt_id: uuid.clone(),
            status: Default::default(),
            net_amount: Default::default(),
            currency: Default::default(),
            save_to_locker: Default::default(),
            error_message: Default::default(),
            offer_amount: Default::default(),
            applied_offer_details: Default::default(),
            applied_overrides: Default::default(),
            payment_method_id: Default::default(),
            payment_method: Default::default(),
            capture_method: Default::default(),
            capture_on: Default::default(),
            confirm: Default::default(),
            authentication_type: Default::default(),
            last_synced: Default::default(),
            cancellation_reason: Default::default(),
            amount_to_capture: Default::default(),
            browser_info: Default::default(),
            payment_token: Default::default(),
            error_code: Default::default(),
            connector_metadata: Default::default(),
            payment_experience: Default::default(),
            payment_method_type: Default::default(),
            payment_method_data: Default::default(),
            business_sub_label: Default::default(),
            straight_through_algorithm: Default::default(),
            preprocessing_step_id: Default::default(),
            mandate_details: Default::default(),
            error_reason: Default::default(),
            connector_response_reference_id: Default::default(),
            multiple_capture_count: Default::default(),
            amount_capturable: Default::default(),
            updated_by: Default::default(),
            authentication_data: Default::default(),
            encoded_data: Default::default(),
            merchant_connector_id: Default::default(),
            unified_code: Default::default(),
            unified_message: Default::default(),
            external_three_ds_authentication_attempted: Default::default(),
            external_threeds_authentication_type: Default::default(),
            authentication_connector: Default::default(),
            authentication_id: Default::default(),
            mandate_data: Default::default(),
            payment_method_billing_address_id: Default::default(),
            fingerprint_id: Default::default(),
            fingerprint_type: Default::default(),
            client_source: Default::default(),
            client_version: Default::default(),
            customer_acceptance: Default::default(),
            profile_id: common_utils::generate_profile_id_of_default_length(),
            organization_id: Default::default(),
            connector_mandate_detail: Default::default(),
            request_extended_authorization: Default::default(),
            extended_authorization_applied: Default::default(),
            extended_authorization_last_applied_at: Default::default(),
            capture_before: Default::default(),
            card_discovery: Default::default(),
            processor_merchant_id: Default::default(),
            created_by: None,
            setup_future_usage_applied: Default::default(),
            routing_approach: Default::default(),
            connector_request_reference_id: Default::default(),
            network_transaction_id: Default::default(),
            network_transaction_link_id: Default::default(),
            network_details: Default::default(),
            is_stored_credential: Default::default(),
            authorized_amount: Default::default(),
            tokenization: Default::default(),
            charge_id: Default::default(),
            charges: Default::default(),
            issuer_error_code: Default::default(),
            issuer_error_message: Default::default(),
            debit_routing_savings: Default::default(),
            is_overcapture_enabled: Default::default(),
            connector_transaction_id: Default::default(),
            encrypted_payment_method_data: Default::default(),
            error_details: Default::default(),
            retry_type: Default::default(),
            installment_data: Default::default(),
            external_surcharge_details: Default::default(),
            sender_payment_instrument_id: Default::default(),
            payment_account_reference: Default::default(),
            active_frm_id: Default::default(),
        };
        let store = state.store.as_ref();
        let key_store_master_key = store.get_master_key().to_vec().into();
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
            .await
            .unwrap();
        let processor_key_store = domain::ProcessorKeyStore::from_untagged(key_store);
        store
            .insert_payment_attempt(
                payment_attempt,
                domain::ProcessorStorageScheme::postgres_only(),
                &processor_key_store,
            )
            .await
            .unwrap();

        let response = store
            .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                &payment_id,
                &domain::ProcessorMerchantId::from(merchant_id),
                &uuid,
                domain::ProcessorStorageScheme::postgres_only(),
                &processor_key_store,
            )
            .await
            .unwrap();
        // checking it after fetch
        assert_eq!(response.mandate_id, Some("man_121212".to_string()));
    }
}
