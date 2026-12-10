//! A recurring payment with a modular payment method may name its customer by the merchant
//! reference when `use_merchant_reference_id_as_customer_id` is on. These tests use the real
//! setting and customer lookups, so they need the local Postgres and Redis. Their rows are
//! committed (test transactions are not shared between connections), each test under a new
//! merchant and organization.
use std::{borrow::Cow, sync::Arc};

use common_utils::{date_time, id_type};
use diesel::{Connection, RunQueryDsl};
use hyperswitch_domain_models::{
    customer::CustomerIdentifiers, payment_methods::PaymentMethodVaultSourceDetails,
};
use hyperswitch_masking::PeekInterface;
use wiremock::{matchers, Mock, MockServer, ResponseTemplate};

use super::super::verify_payment_method_customer;
use crate::{
    configs::settings,
    core::{admin, errors},
    db::StorageImpl,
    routes::{AppState, SessionState},
    services,
    types::{api, domain, storage},
};

struct Setup {
    state: SessionState,
    provider: domain::Provider,
    database_url: String,
    // Keeps the Superposition mock alive for the state.
    _server: MockServer,
}

impl Setup {
    async fn new() -> Self {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let server = MockServer::start().await;
        // Configuration comes from the seed file, which has no value for this setting, so the
        // database row of the organization decides, as in production.
        Mock::given(matchers::path("/experiment-config"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({ "experiments": [], "experiment_groups": [] }),
                ),
            )
            .mount(&server)
            .await;
        // One connection per pool, as in the other Postgres tests, so parallel tests fit within
        // the server's connection limit.
        for database in [
            "MASTER_DATABASE",
            "REPLICA_DATABASE",
            "ACCOUNTS_DATABASE",
            "GLOBAL_DATABASE",
        ] {
            std::env::set_var(format!("ROUTER__{database}__MAX_POOL_SIZE"), "1");
            std::env::set_var(format!("ROUTER__{database}__MIN_IDLE_POOL_SIZE"), "0");
        }
        let mut conf = settings::Settings::new().expect("settings");
        conf.superposition = serde_json::from_value(serde_json::json!({
            "endpoint": server.uri(),
            "token": "", "org_id": "", "workspace_id": "",
            "polling_interval_milliseconds": 300_000,
            "backup_file_path":
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/superposition_seed.toml"),
        }))
        .expect("superposition settings");
        let database = conf.master_database.get_inner();
        let database_url = format!(
            "postgres://{}:{}@{}:{}/{}",
            database.username,
            database.password.peek(),
            database.host,
            database.port,
            database.dbname
        );
        let app_state = Box::pin(AppState::with_storage(
            conf,
            StorageImpl::Postgresql,
            tokio::sync::oneshot::channel().0,
            Box::new(services::MockApiClient),
            env!("CARGO_PKG_NAME"),
        ))
        .await;
        let state = Arc::new(app_state)
            .get_session_state(
                &id_type::TenantId::try_from_string("public".to_string()).expect("tenant"),
                None,
                || {},
            )
            .expect("session state");
        let merchant_id = id_type::MerchantId::try_from(Cow::from(common_utils::generate_id(
            20,
            "recurring_customer",
        )))
        .expect("merchant");
        let request: api::MerchantAccountCreate = serde_json::from_value(serde_json::json!({
            "merchant_id": merchant_id, "merchant_name": "Recurring customer test"
        }))
        .expect("merchant request");
        Box::pin(admin::create_merchant_account(state.clone(), request, None))
            .await
            .expect("merchant");
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(
                &merchant_id,
                &state.store.get_master_key().to_vec().into(),
            )
            .await
            .expect("key store");
        let account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
            .await
            .expect("merchant account");
        let provider =
            domain::Platform::new(account.clone(), key_store.clone(), account, key_store, None)
                .get_provider()
                .clone();
        Self {
            state,
            provider,
            database_url,
            _server: server,
        }
    }

    async fn use_merchant_reference_id(&self) {
        self.state
            .store
            .insert_config(storage::ConfigNew {
                key: format!(
                    "use_merchant_reference_id_as_customer_id_{}",
                    self.provider
                        .get_account()
                        .organization_id
                        .get_string_repr()
                ),
                config: "true".to_string(),
            })
            .await
            .expect("setting");
    }

    /// A customer created by the modular service: a generated ID and the merchant's reference.
    async fn modular_customer(&self, reference: &str) -> id_type::CustomerId {
        let generated = id_type::GlobalCustomerId::generate(&self.state.conf.cell_information.id);
        let customer_id = customer_id(generated.get_string_repr());
        let now = date_time::now();
        self.state
            .store
            .insert_customer(
                domain::Customer {
                    identifiers: CustomerIdentifiers::new(customer_id.clone(), Some(generated)),
                    merchant_id: self.provider.get_account().get_id().clone(),
                    name: None,
                    email: None,
                    phone: None,
                    phone_country_code: None,
                    description: None,
                    created_at: now,
                    metadata: None,
                    modified_at: now,
                    connector_customer: None,
                    address_id: None,
                    default_payment_method_id: None,
                    updated_by: None,
                    version: common_enums::ApiVersion::V2,
                    tax_registration_id: None,
                    document_details: None,
                    created_by: None,
                    last_modified_by: None,
                    preferred_connectors: None,
                },
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
            )
            .await
            .expect("customer");
        // The v1 customer model cannot set the reference; the modular service stores it.
        let mut connection =
            diesel::PgConnection::establish(&self.database_url).expect("database connection");
        diesel::sql_query(
            "UPDATE customers SET merchant_reference_id = $1 WHERE merchant_id = $2 AND customer_id = $3",
        )
        .bind::<diesel::sql_types::Text, _>(reference)
        .bind::<diesel::sql_types::Text, _>(self.provider.get_account().get_id().get_string_repr())
        .bind::<diesel::sql_types::Text, _>(customer_id.get_string_repr())
        .execute(&mut connection)
        .expect("merchant reference");
        customer_id
    }

    async fn verify(
        &self,
        payment_method: &domain::PaymentMethod,
        request_customer_id: &str,
    ) -> errors::RouterResult<()> {
        verify_payment_method_customer(
            &self.state,
            &self.provider,
            payment_method,
            &customer_id(request_customer_id),
        )
        .await
    }
}

fn customer_id(id: &str) -> id_type::CustomerId {
    id_type::CustomerId::try_from(Cow::from(id.to_string())).expect("customer ID")
}

fn payment_method(
    provider: &domain::Provider,
    owner: &id_type::CustomerId,
    version: common_enums::ApiVersion,
) -> domain::PaymentMethod {
    let now = date_time::now();
    domain::PaymentMethod {
        customer_id: Some(owner.clone()),
        merchant_id: provider.get_account().get_id().clone(),
        payment_method_id: "0a_pm_01926c58bc6e77c09e809964e72af8c8".to_string(),
        accepted_currency: None,
        scheme: None,
        token: None,
        cardholder_name: None,
        issuer_name: None,
        issuer_country: None,
        payer_country: None,
        is_stored: None,
        swift_code: None,
        direct_debit_token: None,
        created_at: now,
        last_modified: now,
        payment_method: Some(common_enums::PaymentMethod::Card),
        payment_method_type: Some(common_enums::PaymentMethodType::Credit),
        payment_method_issuer: None,
        payment_method_issuer_code: None,
        metadata: None,
        payment_method_data: None,
        locker_id: None,
        last_used_at: now,
        connector_mandate_details: None,
        customer_acceptance: None,
        status: common_enums::PaymentMethodStatus::Active,
        network_transaction_id: None,
        network_transaction_link_id: None,
        client_secret: None,
        payment_method_billing_address: None,
        updated_by: None,
        version,
        network_token_requestor_reference_id: None,
        network_token_locker_id: None,
        network_token_payment_method_data: None,
        vault_source_details: PaymentMethodVaultSourceDetails::default(),
        created_by: None,
        last_modified_by: None,
        customer_details: None,
        locker_fingerprint_id: None,
        network_tokenization_data: None,
        storage_type: None,
        compatibility_updated_at: None,
        connector_payment_method_details: None,
    }
}

fn is_customer_mismatch(result: errors::RouterResult<()>) -> bool {
    matches!(
        result.as_ref().map_err(|error| error.current_context()),
        Err(errors::ApiErrorResponse::PreconditionFailed { message })
            if message == "customer_id must match mandate customer_id"
    )
}

#[tokio::test]
async fn setting_on_accepts_the_merchant_reference_of_the_owner() {
    let setup = Box::pin(Setup::new()).await;
    setup.use_merchant_reference_id().await;
    let owner = setup.modular_customer("ref_owner").await;
    let card = payment_method(&setup.provider, &owner, common_enums::ApiVersion::V2);
    assert!(setup.verify(&card, "ref_owner").await.is_ok());
}

#[tokio::test]
async fn setting_on_accepts_the_generated_id_of_the_owner() {
    let setup = Box::pin(Setup::new()).await;
    setup.use_merchant_reference_id().await;
    let owner = setup.modular_customer("ref_owner").await;
    let card = payment_method(&setup.provider, &owner, common_enums::ApiVersion::V2);
    assert!(setup.verify(&card, owner.get_string_repr()).await.is_ok());
}

#[tokio::test]
async fn setting_off_still_rejects_the_merchant_reference() {
    let setup = Box::pin(Setup::new()).await;
    let owner = setup.modular_customer("ref_owner").await;
    let card = payment_method(&setup.provider, &owner, common_enums::ApiVersion::V2);
    assert!(is_customer_mismatch(setup.verify(&card, "ref_owner").await));
    assert!(setup.verify(&card, owner.get_string_repr()).await.is_ok());
}

#[tokio::test]
async fn the_reference_of_another_customer_is_rejected() {
    let setup = Box::pin(Setup::new()).await;
    setup.use_merchant_reference_id().await;
    let owner = setup.modular_customer("ref_owner").await;
    setup.modular_customer("ref_other").await;
    let card = payment_method(&setup.provider, &owner, common_enums::ApiVersion::V2);
    assert!(is_customer_mismatch(setup.verify(&card, "ref_other").await));
    assert!(is_customer_mismatch(
        setup.verify(&card, "ref_unknown").await
    ));
}

#[tokio::test]
async fn a_legacy_payment_method_is_compared_with_the_id_as_sent() {
    let setup = Box::pin(Setup::new()).await;
    setup.use_merchant_reference_id().await;
    // A modular customer whose reference equals the legacy owner's ID must not take over.
    setup.modular_customer("legacy_owner").await;
    let card = payment_method(
        &setup.provider,
        &customer_id("legacy_owner"),
        common_enums::ApiVersion::V1,
    );
    assert!(setup.verify(&card, "legacy_owner").await.is_ok());
}
