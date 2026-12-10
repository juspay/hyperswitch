//! Runs the real Redis locks and markers and the real HTTP flows against a mock modular service.
//! Like the other store tests, this needs a local Redis.
use actix_multipart::form::{bytes, text};
use wiremock::{matchers, Mock, MockServer, Request, ResponseTemplate};

use super::*;
use crate::{
    configs::settings,
    db::StorageImpl,
    routes::{app::SessionStateInfo, AppState, SessionState},
    services,
};

const CUSTOMER_KEY: &str = "synthetic_customer_secret";
const HASH_KEY: [u8; 32] = [7; 32];
const CUSTOMER_ID: &str = "0a_cus_01926c58bc6e77c09e809964e72af8c8";

struct Setup {
    state: SessionState,
    server: MockServer,
    merchant_id: id_type::MerchantId,
    api_key: hyperswitch_masking::StrongSecret<String>,
}

impl Setup {
    // Every test uses its own merchant, so that locks and markers of other runs cannot interfere.
    fn new() -> futures::future::LocalBoxFuture<'static, Self> {
        Box::pin(async {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
            let server = MockServer::start().await;
            let mut conf = settings::Settings::new().expect("settings");
            conf.micro_services.payment_methods_base_url.0 =
                url::Url::parse(&server.uri()).expect("URL");
            // Configuration comes from the seed file; the experiments of Superposition are empty.
            Mock::given(matchers::path("/experiment-config"))
                .respond_with(ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({ "experiments": [], "experiment_groups": [] }),
                ))
                .mount(&server)
                .await;
            conf.superposition = serde_json::from_value(serde_json::json!({
                "endpoint": server.uri(),
                "token": "", "org_id": "", "workspace_id": "",
                "polling_interval_milliseconds": 300_000,
                "backup_file_path":
                    concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/superposition_seed.toml"),
            }))
            .expect("superposition settings");
            let api_client = Box::new(services::ProxyClient::new(&conf.proxy).expect("client"));
            let app_state = Box::pin(AppState::with_storage(
                conf,
                StorageImpl::Mock,
                tokio::sync::oneshot::channel().0,
                api_client,
                env!("CARGO_PKG_NAME"),
            ))
            .await;
            let state = Arc::new(app_state)
                .get_session_state(&tenant("public"), None, || {})
                .expect("session state");
            Self {
                state,
                server,
                merchant_id: merchant(&common_utils::generate_id(20, "merchant")),
                api_key: CUSTOMER_KEY.to_string().into(),
            }
            .with_new_request_id()
        })
    }

    /// Locks are owned by a request ID, so a retry needs a new one.
    fn with_new_request_id(mut self) -> Self {
        SessionStateInfo::add_request_id(&mut self.state, router_env::RequestId::new_generated());
        self
    }

    fn customers(&self) -> ServiceBackend<'_> {
        ServiceBackend {
            state: &self.state,
            merchant_id: &self.merchant_id,
            api_key: &self.api_key,
            expires_at: Some(date_time::now() + time::Duration::hours(1)),
            hash_key: &HASH_KEY,
        }
    }

    async fn migrate(&self, rows: Vec<PreparedRow>) -> serde_json::Value {
        let migrator = Migrator {
            customers: self.customers(),
            cards: cards::ServiceCardBackend {
                state: &self.state,
                merchant_id: &self.merchant_id,
            },
            tenant_id: &self.state.tenant.tenant_id,
            merchant_id: &self.merchant_id,
            token_connector: Some(mca("mca_one")),
            budget: BUDGET,
        };
        serde_json::to_value(finish(migrator.migrate(rows).await)).expect("results")
    }

    /// Seconds left, or -2 if there is no marker.
    async fn marker_ttl(&self) -> i64 {
        let customers = self.customers();
        customers
            .redis()
            .expect("redis")
            .get_ttl(&customers.journal_key(&input()))
            .await
            .expect("TTL")
    }

    async fn set_marker_ttl(&self, seconds: i64) {
        let customers = self.customers();
        customers
            .redis()
            .expect("redis")
            .set_expiry(&customers.journal_key(&input()), seconds)
            .await
            .expect("set TTL");
    }

    async fn expire_lock(&self) {
        // The lock key of the customer, as `api_locking` builds it.
        let api_locking::LockAction::Hold { input } =
            self.customers().lock_action(&record().customer_id)
        else {
            panic!("a single lock is expected");
        };
        let key = format!(
            "{}_{}_{}_{}",
            api_locking::API_LOCK_PREFIX,
            self.merchant_id.get_string_repr(),
            input.api_identifier,
            input.unique_locking_key
        );
        let redis = self.customers().redis().expect("redis");
        let deleted = redis.delete_key(&key.as_str().into()).await;
        assert!(deleted.expect("delete").is_key_deleted(), "lock was free");
    }

    async fn mock_list(&self, customers: serde_json::Value, times: u64) {
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/v2/customers/list"))
            .and(matchers::query_param("customer_id", "45630_user_one"))
            .and(matchers::query_param("limit", "2"))
            .and(matchers::header(
                "Authorization",
                format!("api-key={CUSTOMER_KEY}").as_str(),
            ))
            .and(matchers::header("X-Profile-Id", "pro_one"))
            .and(matchers::header("x-tenant-id", "public"))
            .respond_with(ResponseTemplate::new(200).set_body_json(customers))
            .up_to_n_times(times)
            .mount(&self.server)
            .await;
    }

    async fn mock_create(&self, response: ResponseTemplate, times: u64) {
        Mock::given(matchers::method("POST"))
            .and(matchers::path("/v2/customers"))
            .and(matchers::body_json(serde_json::json!({
                "merchant_reference_id": "45630_user_one",
                "name": "Customer Name", "email": "customer@example.com"
            })))
            .respond_with(response)
            .up_to_n_times(times)
            .mount(&self.server)
            .await;
    }

    async fn mock_card(&self, response: ResponseTemplate, times: u64) {
        Mock::given(matchers::method("POST"))
            .and(matchers::path("/v2/payment-methods"))
            .and(matchers::header(
                "X-Merchant-Id",
                self.merchant_id.get_string_repr(),
            ))
            .and(matchers::body_partial_json(serde_json::json!({
                "customer_id": CUSTOMER_ID, "storage_type": "persistent"
            })))
            .respond_with(response)
            .up_to_n_times(times)
            .mount(&self.server)
            .await;
    }

    fn stored_card(&self) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": stored().payment_method_id, "merchant_id": self.merchant_id,
            "customer_id": CUSTOMER_ID, "payment_method_type": "card",
            "payment_method_subtype": "credit", "storage_type": "persistent",
            "created": null, "last_used_at": null
        }))
    }

    async fn requests(&self, method: &str, path: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .expect("recorded requests")
            .into_iter()
            .filter(|request| request.method.as_str() == method && request.url.path() == path)
            .collect()
    }
}

fn existing() -> serde_json::Value {
    serde_json::json!({
        "id": CUSTOMER_ID, "merchant_reference_id": "45630_user_one",
        "name": "Customer Name", "email": "customer@example.com"
    })
}

fn customer_created() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(existing())
}

#[tokio::test]
async fn a_new_customer_and_card_are_stored_and_the_marker_lives_one_day() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([]), 1).await;
    setup.mock_create(customer_created(), 1).await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(setup.stored_card(), 10).await;

    let rows = setup.migrate(vec![Ok(input())]).await;
    assert_eq!(json_at(&rows, "/0/migration_status"), "Success", "{rows}");
    assert_eq!(json_at(&rows, "/0/customer_id"), CUSTOMER_ID);
    assert_eq!(json_at(&rows, "/0/customer_created"), true);
    let ttl = setup.marker_ttl().await;
    assert!((86_300..=86_400).contains(&ttl), "marker TTL is {ttl}");

    // Both locks were released: the same row can run again at once.
    let setup = setup.with_new_request_id();
    let started = std::time::Instant::now();
    let retry = setup.migrate(vec![Ok(input())]).await;
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(json_at(&retry, "/0/migration_status"), "Success");
    assert_eq!(json_at(&retry, "/0/customer_created"), false);
    assert_eq!(
        json_at(&retry, "/0/migration_operation_id"),
        json_at(&rows, "/0/migration_operation_id")
    );
    assert_eq!(setup.requests("POST", "/v2/customers").await.len(), 1);
}

#[tokio::test]
async fn unknown_create_blocks_a_second_create_until_the_marker_expires() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([]), 4).await;
    setup.mock_create(ResponseTemplate::new(503), 1).await;

    let rows = setup.migrate(vec![Ok(input())]).await;
    assert_eq!(
        json_at(&rows, "/0/migration_error"),
        "migration_customer_creation_uncertain"
    );
    assert!(setup.marker_ttl().await > 86_300);

    // A retry before the expiry neither creates the customer nor extends the marker.
    setup.expire_lock().await;
    setup.set_marker_ttl(1_000).await;
    let setup = setup.with_new_request_id();
    let retry = setup.migrate(vec![Ok(input())]).await;
    assert_eq!(
        json_at(&retry, "/0/migration_error"),
        "migration_customer_creation_uncertain"
    );
    assert!((1..=1_000).contains(&setup.marker_ttl().await));
    assert_eq!(setup.requests("POST", "/v2/customers").await.len(), 1);

    // After the expiry the list is checked first, and the customer is created normally.
    setup.set_marker_ttl(1).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(setup.marker_ttl().await, -2);
    let setup = setup.with_new_request_id();
    setup.mock_create(customer_created(), 1).await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(setup.stored_card(), 10).await;
    let recovered = setup.migrate(vec![Ok(input())]).await;
    assert_eq!(
        json_at(&recovered, "/0/migration_status"),
        "Success",
        "{recovered}"
    );
    assert_eq!(json_at(&recovered, "/0/customer_created"), true);
    assert_eq!(setup.requests("POST", "/v2/customers").await.len(), 2);
    assert!(setup.marker_ttl().await > 86_300);
}

#[tokio::test]
async fn refused_create_clears_the_marker_and_releases_the_lock() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([]), 3).await;
    let refused = ResponseTemplate::new(400)
        .set_body_string(r#"{"error":{"message":"bad email customer@example.com"}}"#);
    setup.mock_create(refused, 1).await;
    let rows = setup.migrate(vec![Ok(input())]).await;
    assert_eq!(
        json_at(&rows, "/0/errors/0"),
        serde_json::json!({
            "stage": "customer", "code": "migration_customer_input_invalid",
            "retryable": false, "outcome_uncertain": false, "fields": []
        })
    );
    assert!(!rows.to_string().contains("customer@example.com"));
    assert_eq!(setup.marker_ttl().await, -2);

    let setup = setup.with_new_request_id();
    setup.mock_create(customer_created(), 1).await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(setup.stored_card(), 10).await;
    let retry = setup.migrate(vec![Ok(input())]).await;
    assert_eq!(json_at(&retry, "/0/migration_status"), "Success", "{retry}");
}

#[tokio::test]
async fn rejected_key_is_reported_and_nothing_is_kept() {
    for status in [401, 403] {
        let setup = Setup::new().await;
        setup.mock_list(serde_json::json!([]), 1).await;
        setup.mock_create(ResponseTemplate::new(status), 1).await;
        let rows = setup.migrate(vec![Ok(input())]).await;
        assert_eq!(
            json_at(&rows, "/0/migration_error"),
            "migration_customer_key_rejected"
        );
        assert_eq!(setup.marker_ttl().await, -2);
        assert!(setup.customers().lock(&record().customer_id).await.is_ok());
    }
}

#[tokio::test]
async fn busy_customer_lock_gives_up_before_callers_time_out() {
    let setup = Setup::new().await;
    assert!(setup.customers().lock(&record().customer_id).await.is_ok());
    let setup = setup.with_new_request_id();
    let started = std::time::Instant::now();
    let rows = setup.migrate(vec![Ok(input())]).await;
    let waited = started.elapsed();
    assert!(
        (Duration::from_secs(14)..Duration::from_secs(25)).contains(&waited),
        "waited {waited:?}"
    );
    assert_eq!(
        json_at(&rows, "/0/errors/0"),
        serde_json::json!({
            "stage": "customer", "code": "migration_customer_lock_unavailable",
            "retryable": true, "outcome_uncertain": false, "fields": []
        })
    );
    assert!(setup.requests("GET", "/v2/customers/list").await.is_empty());
    assert!(setup.requests("POST", "/v2/customers").await.is_empty());
}

#[tokio::test]
async fn second_card_is_not_sent_while_the_first_is_unknown() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(ResponseTemplate::new(504), 1).await;
    let mut second = input();
    second.line_number = 2;
    let rows = setup.migrate(vec![Ok(input()), Ok(second)]).await;
    assert_eq!(
        json_at(&rows, "/0/migration_error"),
        "migration_card_storage_uncertain"
    );
    assert_eq!(
        json_at(&rows, "/1/migration_error"),
        "migration_card_lock_unavailable"
    );
    assert_eq!(json_at(&rows, "/1/errors/0/outcome_uncertain"), false);
    assert_eq!(setup.requests("POST", "/v2/payment-methods").await.len(), 1);
}

const MIXED_CSV: &str = "\
customer_id,name,email,raw_card_number,card_expiry_month,card_expiry_year,payment_method_type,billing_address_country,merchant_connector_ids
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,US,
45630_bad_email,Secret Name,secret-email,5555555555554444,12,2099,credit,US,
45630_bad_country,Secret Name,secret@example.com,5555555555554444,12,2099,credit,ZZ,
45630_bad_card,,secret@example.com,5555555555554445,12,2099,credit,US,
45630_bad_mca,Secret Name,secret@example.com,5555555555554444,12,2099,credit,US,mca_unknown
45630_no_subtype,Secret Name,secret@example.com,5555555555554444,12,2099,,US,
45630_short,Secret Name
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,US,
";

fn error_summary(row: &serde_json::Value) -> Vec<String> {
    json_at(row, "/errors")
        .as_array()
        .expect("errors")
        .iter()
        .map(|error| {
            format!(
                "{} {} {}",
                json_at(error, "/stage").as_str().unwrap_or_default(),
                json_at(error, "/code").as_str().unwrap_or_default(),
                json_at(error, "/fields")
            )
        })
        .collect()
}

#[tokio::test]
async fn good_rows_migrate_and_bad_rows_report_line_and_fields() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(setup.stored_card(), 10).await;
    let form = migration::PaymentMethodsMigrateForm {
        file: bytes::Bytes {
            data: actix_web::web::Bytes::from_static(MIXED_CSV.as_bytes()),
            content_type: None,
            file_name: None,
        },
        merchant_id: text::Text(setup.merchant_id.clone()),
        merchant_connector_id: None,
        merchant_connector_ids: Some(text::Text("mca_one".to_string())),
        use_modular_customer_creation: Some(text::Text(true)),
    };
    let (merchant_id, batch, mcas) = form
        .validate_and_get_payment_method_records(Some(setup.api_key.clone()))
        .expect("form");
    let migration::MigrationBatch::Modular(batch) = batch else {
        panic!("modular batch expected");
    };
    let profiles = ProfilesByMca::from([
        (mca("mca_one"), Ok(profile("pro_one"))),
        (mca("mca_unknown"), Err(ErrorCode::CustomerProfileInvalid)),
    ]);
    let rows = batch.parse_rows().expect("CSV");
    let rows = validate(rows, &merchant_id, mcas.as_deref());
    let prepared = rows
        .into_iter()
        .map(|row| prepare_row(&setup.state, &profiles, row));
    let rows = setup
        .migrate(futures::future::join_all(prepared).await)
        .await;

    let results = rows.as_array().expect("rows");
    let invalid = |code: &str, fields: &str| format!("input migration_{code} {fields}");
    let expected = [
        (Some("45630_user_one"), Some("pro_one"), vec![]),
        (
            Some("45630_bad_email"),
            Some("pro_one"),
            vec![invalid("customer_input_invalid", r#"["email"]"#)],
        ),
        (
            Some("45630_bad_country"),
            Some("pro_one"),
            vec![invalid(
                "card_input_invalid",
                r#"["billing_address_country"]"#,
            )],
        ),
        (
            Some("45630_bad_card"),
            Some("pro_one"),
            vec![
                invalid("customer_input_invalid", r#"["name"]"#),
                invalid("card_input_invalid", r#"["raw_card_number"]"#),
            ],
        ),
        (
            Some("45630_bad_mca"),
            None,
            vec![invalid(
                "customer_profile_invalid",
                r#"["merchant_connector_ids"]"#,
            )],
        ),
        (
            Some("45630_no_subtype"),
            Some("pro_one"),
            vec![invalid(
                "card_subtype_unavailable",
                r#"["payment_method_type"]"#,
            )],
        ),
        (
            None,
            Some("pro_one"),
            vec![invalid("customer_input_invalid", "[]")],
        ),
        (Some("45630_user_one"), Some("pro_one"), vec![]),
    ];
    assert_eq!(results.len(), expected.len());
    for (index, (row, (reference, profile, errors))) in results.iter().zip(expected).enumerate() {
        assert_eq!(json_at(row, "/line_number"), index + 1);
        assert_eq!(
            json_at(row, "/merchant_reference_id"),
            serde_json::json!(reference)
        );
        assert_eq!(json_at(row, "/profile_id"), serde_json::json!(profile));
        let status = if errors.is_empty() {
            "Success"
        } else {
            "Failed"
        };
        assert_eq!(json_at(row, "/migration_status"), status);
        assert_eq!(error_summary(row), errors);
    }
    for value in [
        "Secret",
        "secret",
        "Customer Name",
        "example.com",
        "5555555555554444",
        "5555555555554445",
        "4242424242424242",
        CUSTOMER_KEY,
    ] {
        assert!(!rows.to_string().contains(value), "leaked {value}: {rows}");
    }
    // Only the two good rows reached the service.
    assert_eq!(setup.requests("POST", "/v2/payment-methods").await.len(), 2);
    assert!(setup.requests("POST", "/v2/customers").await.is_empty());
}

// ---- Network transaction ID and connector token ----

const DETAILS_CSV: &str = "\
customer_id,name,email,raw_card_number,card_expiry_month,card_expiry_year,payment_method_type,original_transaction_id,payment_instrument_id,connector_customer_id
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,,,
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,123456789012345,,
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,,pm_synthetic_token_one,cus_synthetic_one
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,123456789012345,pm_synthetic_token_one,cus_synthetic_one
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,,pm_secret_token,
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,10455 secret,,
";

const UPDATE_PATH: &str =
    "/v2/payment-methods/0a_pm_01926c58bc6e77c09e809964e72af8c8/update-saved-payment-method";

impl Setup {
    /// Parses the CSV through the real form, validation and preparation, as the batch does.
    async fn prepare_csv(&self, csv: &'static str) -> Vec<PreparedRow> {
        let form = migration::PaymentMethodsMigrateForm {
            file: bytes::Bytes {
                data: actix_web::web::Bytes::from_static(csv.as_bytes()),
                content_type: None,
                file_name: None,
            },
            merchant_id: text::Text(self.merchant_id.clone()),
            merchant_connector_id: None,
            merchant_connector_ids: Some(text::Text("mca_one".to_string())),
            use_modular_customer_creation: Some(text::Text(true)),
        };
        let (merchant_id, batch, mcas) = form
            .validate_and_get_payment_method_records(Some(self.api_key.clone()))
            .expect("form");
        let migration::MigrationBatch::Modular(batch) = batch else {
            panic!("modular batch expected");
        };
        let rows = validate(
            batch.parse_rows().expect("CSV"),
            &merchant_id,
            mcas.as_deref(),
        );
        assert_eq!(token_connector(&rows).ok(), Some(Some(mca("mca_one"))));
        let profiles = ProfilesByMca::from([(mca("mca_one"), Ok(profile("pro_one")))]);
        futures::future::join_all(
            rows.into_iter()
                .map(|row| prepare_row(&self.state, &profiles, row)),
        )
        .await
    }

    async fn mock_update(&self, response: ResponseTemplate, times: u64) {
        Mock::given(matchers::method("PUT"))
            .and(matchers::path(UPDATE_PATH))
            .and(matchers::header(
                "X-Merchant-Id",
                self.merchant_id.get_string_repr(),
            ))
            .and(matchers::header("X-Profile-Id", "pro_one"))
            .respond_with(response)
            .up_to_n_times(times)
            .mount(&self.server)
            .await;
    }

    fn updated_card(&self, details: serde_json::Value) -> ResponseTemplate {
        let mut body = serde_json::json!({
            "id": stored().payment_method_id, "merchant_id": self.merchant_id,
            "customer_id": CUSTOMER_ID, "payment_method_type": "card",
            "payment_method_subtype": "credit", "storage_type": "persistent"
        });
        body.as_object_mut()
            .expect("body")
            .extend(details.as_object().expect("details").clone());
        ResponseTemplate::new(200).set_body_json(body)
    }
}

fn stored_details() -> serde_json::Value {
    serde_json::json!({
        "network_transaction_id": "123456789012345",
        "connector_tokens": [{
            "connector_id": "mca_one", "token_type": "multi_use", "status": "active",
            "connector_token_request_reference_id": null, "original_payment_authorized_amount": null,
            "original_payment_authorized_currency": null, "metadata": null,
            "connector_customer_id": "cus_synthetic_one", "token": "pm_synthetic_token_one"
        }]
    })
}

#[tokio::test]
async fn connector_details_are_stored_with_the_card_auth_after_the_card() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(setup.stored_card(), 10).await;
    setup
        .mock_update(setup.updated_card(stored_details()), 10)
        .await;
    let rows = setup.migrate(setup.prepare_csv(DETAILS_CSV).await).await;

    let expected = [
        ("Success", false, false, vec![]),
        ("Success", true, false, vec![]),
        ("Success", false, true, vec![]),
        ("Success", true, true, vec![]),
        (
            "Failed",
            false,
            false,
            vec![r#"input migration_card_input_invalid ["connector_customer_id"]"#.to_string()],
        ),
        (
            "Failed",
            false,
            false,
            vec![r#"input migration_card_input_invalid ["original_transaction_id"]"#.to_string()],
        ),
    ];
    let results = rows.as_array().expect("rows");
    assert_eq!(results.len(), expected.len());
    for (index, (row, (status, ntid, token, errors))) in results.iter().zip(expected).enumerate() {
        assert_eq!(json_at(row, "/line_number"), index + 1, "{row}");
        assert_eq!(json_at(row, "/migration_status"), status, "{row}");
        assert_eq!(
            json_at(row, "/network_transaction_id_migrated"),
            ntid,
            "{row}"
        );
        assert_eq!(
            json_at(row, "/connector_mandate_details_migrated"),
            token,
            "{row}"
        );
        assert_eq!(error_summary(row), errors);
    }
    for value in ["secret", "pm_synthetic", "cus_synthetic", "123456789012345"] {
        assert!(!rows.to_string().contains(value), "leaked {value}: {rows}");
    }

    assert_eq!(setup.requests("POST", "/v2/payment-methods").await.len(), 4);
    let updates = setup.requests("PUT", UPDATE_PATH).await;
    assert_eq!(updates.len(), 3);
    for update in &updates {
        // The card auth: internal key with merchant and profile, never the customer key.
        assert!(update.headers.contains_key("x-internal-api-key"));
        assert!(!update.headers.contains_key("authorization"));
    }
    let bodies = updates
        .iter()
        .map(|update| serde_json::from_slice::<serde_json::Value>(&update.body).expect("body"))
        .collect::<serde_json::Value>();
    assert_eq!(
        json_at(&bodies, "/0/network_transaction_id"),
        "123456789012345"
    );
    assert!(json_at(&bodies, "/0/connector_token_details").is_null());
    assert!(json_at(&bodies, "/1/network_transaction_id").is_null());
    assert_eq!(
        json_at(&bodies, "/2/connector_token_details"),
        json_at(&stored_details(), "/connector_tokens/0")
    );
}

#[tokio::test]
async fn failed_updates_keep_the_card_and_a_retry_completes_the_row() {
    let setup = Setup::new().await;
    setup.mock_list(serde_json::json!([existing()]), 10).await;
    setup.mock_card(setup.stored_card(), 10).await;
    // An upstream error, then an answer that does not carry the token.
    setup.mock_update(ResponseTemplate::new(500), 1).await;
    setup
        .mock_update(
            setup.updated_card(serde_json::json!({ "network_transaction_id": "123456789012345" })),
            1,
        )
        .await;
    const BOTH_CSV: &str = "\
customer_id,name,email,raw_card_number,card_expiry_month,card_expiry_year,payment_method_type,original_transaction_id,payment_instrument_id,connector_customer_id
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,123456789012345,pm_synthetic_token_one,cus_synthetic_one
45630_user_one,Customer Name,customer@example.com,4242424242424242,12,2099,credit,123456789012345,pm_synthetic_token_one,cus_synthetic_one
";
    let rows = setup.migrate(setup.prepare_csv(BOTH_CSV).await).await;
    for row in ["/0", "/1"] {
        assert_eq!(json_at(&rows, &format!("{row}/migration_status")), "Failed");
        assert_eq!(json_at(&rows, &format!("{row}/card_migrated")), true);
        assert_eq!(
            json_at(&rows, &format!("{row}/payment_method_id")),
            stored().payment_method_id
        );
        assert_eq!(
            json_at(&rows, &format!("{row}/migration_error")),
            "migration_card_connector_details_failed"
        );
        assert_eq!(json_at(&rows, &format!("{row}/errors/0/retryable")), true);
        assert_eq!(
            json_at(&rows, &format!("{row}/network_transaction_id_migrated")),
            false
        );
    }

    // The same rows again: the service returns the same card and the update succeeds.
    setup
        .mock_update(setup.updated_card(stored_details()), 10)
        .await;
    let setup = setup.with_new_request_id();
    let retry = setup.migrate(setup.prepare_csv(BOTH_CSV).await).await;
    for row in ["/0", "/1"] {
        assert_eq!(
            json_at(&retry, &format!("{row}/migration_status")),
            "Success"
        );
        assert_eq!(
            json_at(&retry, &format!("{row}/payment_method_id")),
            stored().payment_method_id
        );
        assert_eq!(
            json_at(&retry, &format!("{row}/connector_mandate_details_migrated")),
            true
        );
    }
    assert_eq!(setup.requests("PUT", UPDATE_PATH).await.len(), 4);
}
