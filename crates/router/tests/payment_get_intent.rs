// Integration test: assertions use panic!/expect(); allow the production-code
// lints the v2 clippy profile denies.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
#![cfg(feature = "v2")]

use std::{borrow::Cow, sync::Arc};

use actix_web::test::{call_service, init_service, read_body, TestRequest};
use api_models::payments::PaymentsGetIntentRequest;
use common_enums::{
    ApiVersion, CaptureMethod, Currency, EnablePaymentLinkRequest, IntentStatus,
    MerchantAccountType, MitExemptionRequest, PresenceOfCustomerDuringPayment,
    RequestIncrementalAuthorization, RevenueRecoveryTriggerModel, SplitTxnsEnabled,
};
use common_utils::{
    date_time, id_type,
    types::{keymanager::Identifier, MinorUnit},
};
use diesel_models::enums::{MerchantStorageScheme, ReconStatus};
use hyperswitch_domain_models::{
    payments::{AmountDetails, HeaderPayload, PaymentIntent, PaymentIntentData},
    platform::Platform,
};
use hyperswitch_masking::PeekInterface;
use router::{
    configs::settings::Settings,
    core::{
        api_keys::PlaintextApiKey,
        errors,
        payments::operations::{GetTracker, PaymentGetIntent},
    },
    db::StorageImpl,
    mk_app,
    routes::{AppState, SessionState},
    services,
    types::{api::PaymentGetIntent as PaymentGetIntentFlow, domain, storage},
};
use tokio::sync::oneshot;
use wiremock::{
    matchers::{any, path_regex},
    Mock, MockServer, ResponseTemplate,
};

async fn build_test_app_and_state() -> (AppState, SessionState, MockServer) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let superposition_server = MockServer::start().await;
    Mock::given(path_regex(".*experiment.*"))
        .respond_with(ResponseTemplate::new(304))
        .mount(&superposition_server)
        .await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(500))
        .mount(&superposition_server)
        .await;

    let mut conf = Settings::new().expect("valid settings");
    let seed_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../config/superposition_seed.toml");
    let sp = conf.superposition.get_inner();
    conf.superposition = serde_json::from_value(serde_json::json!({
        "endpoint": superposition_server.uri(),
        "token": sp.token.peek(),
        "org_id": sp.org_id,
        "workspace_id": sp.workspace_id,
        "polling_interval_milliseconds": sp.polling_interval_milliseconds,
        "request_timeout_milliseconds": sp.request_timeout_milliseconds,
        "backup_file_path": if seed_path.exists() { Some(seed_path) } else { sp.backup_file_path.clone() },
    }))
    .expect("valid superposition config");
    let (tx, _rx) = oneshot::channel();
    let app_state = Box::pin(AppState::with_storage(
        conf,
        StorageImpl::Mock,
        tx,
        Box::new(services::MockApiClient),
        env!("CARGO_PKG_NAME"),
    ))
    .await;
    let session_state = Arc::new(app_state.clone())
        .get_session_state(
            &id_type::TenantId::try_from_string("public".to_string()).expect("valid tenant id"),
            None,
            || {},
        )
        .expect("session state");
    session_state
        .store
        .insert_config(storage::ConfigNew {
            key: router::core::configs::payment_callback::PaymentCallbackConfig::KEY.to_string(),
            config: r#"{"mode":"legacy"}"#.to_string(),
        })
        .await
        .expect("insert payment_callback config");
    (app_state, session_state, superposition_server)
}

async fn seed_merchant_and_api_key(
    state: &SessionState,
    merchant_id_str: &str,
    org_id: &id_type::OrganizationId,
) -> (Platform, String) {
    let now = date_time::now();
    let merchant_id = id_type::MerchantId::try_from(Cow::Owned(merchant_id_str.to_string()))
        .expect("valid merchant id");
    let master_key = state.store.get_master_key().to_vec();
    let key_manager_state = &state.into();
    let encrypted_key = domain::types::crypto_operation(
        key_manager_state,
        common_utils::type_name!(domain::MerchantKeyStore),
        domain::types::CryptoOperation::EncryptLocally(
            services::generate_aes256_key()
                .expect("generate aes key")
                .to_vec()
                .into(),
        ),
        Identifier::Merchant(merchant_id.clone()),
        &master_key,
    )
    .await
    .and_then(|val| val.try_into_operation())
    .expect("encrypt merchant key");

    let key_store = state
        .accounts_store
        .insert_merchant_key_store(
            domain::MerchantKeyStore {
                merchant_id: merchant_id.clone(),
                key: encrypted_key,
                created_at: now,
            },
            &master_key.into(),
        )
        .await
        .expect("insert merchant key store");

    let merchant_account = state
        .accounts_store
        .insert_merchant(
            domain::MerchantAccount::from(domain::MerchantAccountSetter {
                id: merchant_id.clone(),
                merchant_name: None,
                merchant_details: None,
                publishable_key: format!("pk_test_{merchant_id_str}"),
                storage_scheme: MerchantStorageScheme::PostgresOnly,
                metadata: None,
                created_at: now,
                modified_at: now,
                organization_id: org_id.clone(),
                recon_status: ReconStatus::NotRequested,
                is_platform_account: false,
                version: ApiVersion::V2,
                product_type: None,
                merchant_account_type: MerchantAccountType::Standard,
                fingerprint_secret: None,
                apple_pay_certificates: None,
                apple_pay_certificates_encrypted: None,
                google_pay_decryption_config: None,
                google_pay_decryption_config_encrypted: None,
            }),
            &key_store,
        )
        .await
        .expect("insert merchant account");

    let plaintext = format!("snd_test_{merchant_id_str}_secret_key");
    let plaintext_api_key = PlaintextApiKey::from(plaintext.as_str());
    let hash_key = state
        .conf
        .api_keys
        .get_inner()
        .get_hash_key()
        .expect("api key hash key");

    state
        .store
        .insert_api_key(storage::ApiKeyNew {
            key_id: PlaintextApiKey::new_key_id(),
            merchant_id,
            name: format!("test_key_{merchant_id_str}"),
            description: None,
            hashed_api_key: plaintext_api_key.keyed_hash(hash_key.peek()).into(),
            prefix: plaintext_api_key.prefix(),
            created_at: now,
            expires_at: None,
            last_used: None,
        })
        .await
        .expect("insert api key");

    let platform = Platform::new(
        merchant_account.clone(),
        key_store.clone(),
        merchant_account,
        key_store,
        None,
    );
    (platform, plaintext)
}

async fn seed_profile(
    state: &SessionState,
    platform: &Platform,
    profile_id_str: &str,
) -> domain::Profile {
    let now = date_time::now();
    let profile_id = id_type::ProfileId::try_from(Cow::Owned(profile_id_str.to_string()))
        .expect("valid profile id");
    let profile = domain::Profile::from(domain::ProfileSetter {
        id: profile_id,
        merchant_id: platform.get_processor().get_account().get_id().clone(),
        profile_name: format!("profile_{profile_id_str}"),
        created_at: now,
        modified_at: now,
        return_url: None,
        enable_payment_response_hash: false,
        payment_response_hash_key: None,
        redirect_to_merchant_with_http_post: false,
        webhook_details: None,
        metadata: None,
        is_recon_enabled: false,
        applepay_verified_domains: None,
        payment_link_config: None,
        session_expiry: None,
        authentication_connector_details: None,
        payout_link_config: None,
        is_extended_card_info_enabled: None,
        extended_card_info_config: None,
        is_connector_agnostic_mit_enabled: None,
        use_billing_as_payment_method_billing: None,
        collect_shipping_details_from_wallet_connector: None,
        collect_billing_details_from_wallet_connector: None,
        outgoing_webhook_custom_http_headers: None,
        always_collect_billing_details_from_wallet_connector: None,
        always_collect_shipping_details_from_wallet_connector: None,
        routing_algorithm_id: None,
        order_fulfillment_time: None,
        order_fulfillment_time_origin: None,
        frm_routing_algorithm_id: None,
        payout_routing_algorithm_id: None,
        default_fallback_routing: None,
        should_collect_cvv_during_payment: None,
        tax_connector_id: None,
        is_tax_connector_enabled: false,
        is_network_tokenization_enabled: false,
        is_click_to_pay_enabled: false,
        authentication_product_ids: None,
        three_ds_decision_manager_config: None,
        card_testing_guard_config: None,
        card_testing_secret_key: None,
        is_clear_pan_retries_enabled: false,
        is_debit_routing_enabled: false,
        merchant_business_country: None,
        revenue_recovery_retry_algorithm_type: None,
        revenue_recovery_retry_algorithm_data: None,
        is_iframe_redirection_enabled: None,
        is_external_vault_enabled: None,
        external_vault_connector_details: None,
        merchant_category_code: None,
        merchant_country_code: None,
        split_txns_enabled: SplitTxnsEnabled::default(),
        revenue_recovery_trigger_model: RevenueRecoveryTriggerModel::default(),
        billing_processor_id: None,
        surcharge_connector_details: None,
        revenue_recovery_config: None,
    });

    state
        .accounts_store
        .insert_business_profile(platform.get_processor().get_key_store(), profile)
        .await
        .expect("insert business profile")
}

async fn seed_payment_intent(
    state: &SessionState,
    platform: &Platform,
    profile: &domain::Profile,
    organization_id: &id_type::OrganizationId,
) -> id_type::GlobalPaymentId {
    let now = date_time::now();
    let payment_id = id_type::GlobalPaymentId::generate(&state.conf.cell_information.id);
    let merchant_id = platform.get_processor().get_account().get_id().clone();

    let payment_intent = PaymentIntent {
        id: payment_id.clone(),
        merchant_id: merchant_id.clone(),
        status: IntentStatus::RequiresPaymentMethod,
        amount_details: AmountDetails {
            order_amount: MinorUnit::new(1000),
            currency: Currency::USD,
            shipping_cost: None,
            tax_details: None,
            skip_external_tax_calculation: Default::default(),
            skip_surcharge_calculation: Default::default(),
            surcharge_amount: None,
            tax_on_surcharge: None,
            amount_captured: None,
        },
        amount_captured: None,
        customer_id: None,
        description: None,
        return_url: None,
        metadata: None,
        statement_descriptor: None,
        created_at: now,
        modified_at: now,
        last_synced: None,
        setup_future_usage: Default::default(),
        active_attempt_id: None,
        active_attempt_id_type: Default::default(),
        active_attempts_group_id: None,
        order_details: None,
        allowed_payment_method_types: None,
        connector_metadata: None,
        feature_metadata: None,
        attempt_count: 0,
        profile_id: profile.get_id().clone(),
        profile_acquirer_id: None,
        payment_link_id: None,
        frm_merchant_decision: None,
        updated_by: MerchantStorageScheme::PostgresOnly.to_string(),
        request_incremental_authorization: RequestIncrementalAuthorization::default(),
        split_txns_enabled: SplitTxnsEnabled::default(),
        authorization_count: Some(0),
        session_expiry: now,
        request_external_three_ds_authentication: Default::default(),
        frm_metadata: None,
        customer_details: None,
        merchant_reference_id: None,
        billing_address: None,
        shipping_address: None,
        capture_method: CaptureMethod::default(),
        authentication_type: None,
        prerouting_algorithm: None,
        organization_id: organization_id.clone(),
        enable_payment_link: EnablePaymentLinkRequest::default(),
        apply_mit_exemption: MitExemptionRequest::default(),
        customer_present: PresenceOfCustomerDuringPayment::default(),
        payment_link_config: None,
        routing_algorithm_id: None,
        split_payments: None,
        force_3ds_challenge: None,
        force_3ds_challenge_trigger: None,
        processor_merchant_id: merchant_id,
        created_by: None,
        is_iframe_redirection_enabled: None,
        is_payment_id_from_merchant: None,
        enable_partial_authorization: false.into(),
        external_surcharge_strategy: None,
        external_surcharge_applicable: None,
        is_account_funded_transaction: None,
        recipient_details: None,
        enable_avs_check: None,
        enable_account_name_verification: None,
        mit_category: None,
        settlement_conclusion_applied: None,
        sender_details: None,
    };

    state
        .store
        .insert_payment_intent(
            payment_intent,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_storage_scheme(),
        )
        .await
        .expect("insert payment intent");

    payment_id
}

#[actix_web::test]
async fn get_intent_enforces_merchant_and_profile_scope_over_http() {
    let (app_state, state, _superposition_server) = Box::pin(build_test_app_and_state()).await;
    let request_body_limit = app_state.conf.server.request_body_limit;
    let app = init_service(mk_app(app_state, request_body_limit)).await;

    let org_id = id_type::OrganizationId::default();
    let (platform_m1, api_key_m1) = seed_merchant_and_api_key(&state, "merchant_1", &org_id).await;
    let profile_a = seed_profile(&state, &platform_m1, "profile_a").await;
    let profile_b = seed_profile(&state, &platform_m1, "profile_b").await;

    let (platform_m2, api_key_m2) = seed_merchant_and_api_key(&state, "merchant_2", &org_id).await;
    let profile_m2 = seed_profile(&state, &platform_m2, "profile_m2").await;

    let payment_a = seed_payment_intent(&state, &platform_m1, &profile_a, &org_id).await;
    let payment_b = seed_payment_intent(&state, &platform_m1, &profile_b, &org_id).await;

    // 1. Positive control: Profile A retrieves its own payment intent.
    let req = TestRequest::get()
        .uri(&format!(
            "/v2/payments/{}/get-intent",
            payment_a.get_string_repr()
        ))
        .insert_header(("Authorization", format!("api-key={api_key_m1}")))
        .insert_header((
            "X-Profile-Id",
            profile_a.get_id().get_string_repr().to_string(),
        ))
        .to_request();
    let res = call_service(&app, req).await;
    let status = res.status();
    let raw_body = read_body(res).await;
    assert_eq!(
        status,
        actix_web::http::StatusCode::OK,
        "unexpected response: {}",
        String::from_utf8_lossy(&raw_body)
    );
    let body: serde_json::Value = serde_json::from_slice(&raw_body).expect("json body");
    assert_eq!(
        body.get("id").and_then(|val| val.as_str()),
        Some(payment_a.get_string_repr())
    );

    // 2. Same-merchant cross-profile: Profile B must NOT retrieve Profile A's payment.
    let req = TestRequest::get()
        .uri(&format!(
            "/v2/payments/{}/get-intent",
            payment_a.get_string_repr()
        ))
        .insert_header(("Authorization", format!("api-key={api_key_m1}")))
        .insert_header((
            "X-Profile-Id",
            profile_b.get_id().get_string_repr().to_string(),
        ))
        .to_request();
    let res = call_service(&app, req).await;
    let status = res.status();
    let raw_body = read_body(res).await;
    assert_eq!(
        status,
        actix_web::http::StatusCode::NOT_FOUND,
        "expected cross-profile request to be rejected, got body: {}",
        String::from_utf8_lossy(&raw_body)
    );
    let body: serde_json::Value = serde_json::from_slice(&raw_body).expect("json body");
    assert_eq!(
        body.get("error")
            .and_then(|err| err.get("code"))
            .and_then(|code| code.as_str()),
        Some("HE_02")
    );

    // 3. Positive control: Profile B retrieves its own payment intent.
    let req = TestRequest::get()
        .uri(&format!(
            "/v2/payments/{}/get-intent",
            payment_b.get_string_repr()
        ))
        .insert_header(("Authorization", format!("api-key={api_key_m1}")))
        .insert_header((
            "X-Profile-Id",
            profile_b.get_id().get_string_repr().to_string(),
        ))
        .to_request();
    let res = call_service(&app, req).await;
    let status = res.status();
    let raw_body = read_body(res).await;
    assert_eq!(
        status,
        actix_web::http::StatusCode::OK,
        "unexpected response: {}",
        String::from_utf8_lossy(&raw_body)
    );
    let body: serde_json::Value = serde_json::from_slice(&raw_body).expect("json body");
    assert_eq!(
        body.get("id").and_then(|val| val.as_str()),
        Some(payment_b.get_string_repr())
    );

    // 4. Cross-merchant: Merchant 2 must NOT retrieve Merchant 1's payment.
    let req = TestRequest::get()
        .uri(&format!(
            "/v2/payments/{}/get-intent",
            payment_a.get_string_repr()
        ))
        .insert_header(("Authorization", format!("api-key={api_key_m2}")))
        .insert_header((
            "X-Profile-Id",
            profile_m2.get_id().get_string_repr().to_string(),
        ))
        .to_request();
    let res = call_service(&app, req).await;
    let status = res.status();
    let raw_body = read_body(res).await;
    assert_eq!(
        status,
        actix_web::http::StatusCode::NOT_FOUND,
        "expected cross-merchant request to be rejected, got body: {}",
        String::from_utf8_lossy(&raw_body)
    );
    let body: serde_json::Value = serde_json::from_slice(&raw_body).expect("json body");
    assert_eq!(
        body.get("error")
            .and_then(|err| err.get("code"))
            .and_then(|code| code.as_str()),
        Some("HE_02")
    );
}

#[tokio::test]
async fn get_trackers_rejects_mismatched_merchant_or_profile() {
    let (_app_state, state, _superposition_server) = Box::pin(build_test_app_and_state()).await;
    let org_id = id_type::OrganizationId::default();
    let (platform_m1, _) = seed_merchant_and_api_key(&state, "merchant_1", &org_id).await;
    let profile_a = seed_profile(&state, &platform_m1, "profile_a").await;
    let profile_b = seed_profile(&state, &platform_m1, "profile_b").await;
    let (platform_m2, _) = seed_merchant_and_api_key(&state, "merchant_2", &org_id).await;
    let profile_m2_same_id = seed_profile(&state, &platform_m2, "profile_a").await;

    let payment_a = seed_payment_intent(&state, &platform_m1, &profile_a, &org_id).await;
    let request = PaymentsGetIntentRequest {
        id: payment_a.clone(),
    };

    // Cross-profile under the same merchant is rejected with PaymentNotFound.
    let Err(err) = GetTracker::<
        PaymentGetIntentFlow,
        PaymentIntentData<PaymentGetIntentFlow>,
        PaymentsGetIntentRequest,
    >::get_trackers(
        &PaymentGetIntent,
        &state,
        &payment_a,
        &request,
        &platform_m1,
        &profile_b,
        &HeaderPayload::default(),
    )
    .await
    else {
        panic!("cross-profile retrieval must fail");
    };
    assert!(matches!(
        err.current_context(),
        errors::ApiErrorResponse::PaymentNotFound
    ));

    // Cross-merchant even with matching profile_id string is rejected with PaymentNotFound.
    let Err(err) = GetTracker::<
        PaymentGetIntentFlow,
        PaymentIntentData<PaymentGetIntentFlow>,
        PaymentsGetIntentRequest,
    >::get_trackers(
        &PaymentGetIntent,
        &state,
        &payment_a,
        &request,
        &platform_m2,
        &profile_m2_same_id,
        &HeaderPayload::default(),
    )
    .await
    else {
        panic!("cross-merchant retrieval must fail");
    };
    assert!(matches!(
        err.current_context(),
        errors::ApiErrorResponse::PaymentNotFound
    ));
}
