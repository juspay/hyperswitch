//! Account Funding Transaction (AFT) tests: router data goes in, and the exact form body and
//! headers Stripe would receive come out.
//!
//! The expected bodies are the same ones hyperswitch-prism tests for its Stripe connector, so both
//! routes send Stripe the same request.

use std::{collections::BTreeMap, marker::PhantomData, str::FromStr};

use api_models::{payments::RecipientDetails, sender::SenderDetails};
use common_enums::{AttemptStatus, PaymentMethod, PaymentMethodType};
use common_types::payments::{
    ApplePayCryptogramData, ApplePayPaymentData, ApplePayPredecryptData, GPayPredecryptData,
    GpayTokenizationData,
};
use common_utils::{id_type, types::MinorUnit};
use error_stack::Report;
use hyperswitch_domain_models::{
    address::Address,
    connector_endpoints::Connectors,
    mandates::{ConnectorMandateReferenceId, MandateIds, MandateReferenceId, NetworkMandateIdRef},
    payment_address::PaymentAddress,
    payment_method_data::{
        ApplePayWalletData, ApplepayPaymentMethod, BankRedirectData, Card,
        CardDetailsForNetworkTransactionId, GooglePayAssuranceDetails, GooglePayPaymentMethodInfo,
        GooglePayWalletData, PayLaterData, PaymentMethodData, WalletData,
    },
    router_data::{
        ConnectorAuthType, ErrorResponse, PaymentMethodToken, RecurringMandatePaymentData,
        RouterData,
    },
    router_flow_types::{Authorize, PSync},
    router_request_types::{PaymentsAuthorizeData, PaymentsSyncData, ResponseId},
    router_response_types::PaymentsResponseData,
    types::PaymentsAuthorizeRouterData,
};
use hyperswitch_interfaces::{api::ConnectorIntegration, errors::ConnectorError, types::Response};
use hyperswitch_masking::{Maskable, PeekInterface, Secret};
use serde_json::{json, Value};

use super::{transformers::PaymentIntentRequest, Stripe};

const SENDER: &str = "payment_details[money_services][account_funding][sender_details]";
const BENEFICIARY: &str = "payment_details[money_services][beneficiary_details]";
const TRANSACTION_TYPE: &str = "payment_details[money_services][transaction_type]";
const CATEGORY: &str =
    "payment_method_options[card][payment_details][money_services][account_funding][digital_asset_category]";
const TOKENIZATION_METHOD: &str = "payment_method_data[card][network_token][tokenization_method]";

const DEFAULT_VERSION: &str = "2022-11-15";
const AFT_VERSION: &str = "2026-06-24.preview";

type TestResult<T> = Result<T, Report<ConnectorError>>;
type Body = BTreeMap<String, String>;

/// What Stripe would receive: the decoded form body, and the value of every `stripe-version` header.
#[derive(Debug, PartialEq)]
struct Sent {
    body: Body,
    versions: Vec<String>,
}

fn secret(value: &str) -> Secret<String> {
    Secret::new(value.to_string())
}

fn card_number(value: &str) -> cards::CardNumber {
    cards::CardNumber::from_str(value).unwrap()
}

/// How the customer pays: the payment method, and what core resolved for it.
#[derive(Clone)]
struct Payment {
    data: PaymentMethodData,
    token: Option<PaymentMethodToken>,
    method: PaymentMethod,
    /// Type of the payment method, taken from the request or from the stored mandate.
    method_type: Option<PaymentMethodType>,
    mandate: Option<MandateReferenceId>,
}

impl Payment {
    fn new(data: PaymentMethodData, method: PaymentMethod) -> Self {
        Self {
            data,
            token: None,
            method,
            method_type: None,
            mandate: None,
        }
    }
}

fn card() -> Payment {
    Payment::new(
        PaymentMethodData::Card(Card {
            card_number: card_number("4000000000000150"),
            card_exp_month: secret("12"),
            card_exp_year: secret("2030"),
            card_cvc: secret("123"),
            ..Default::default()
        }),
        PaymentMethod::Card,
    )
}

fn wallet(data: WalletData, token: PaymentMethodToken) -> Payment {
    Payment {
        token: Some(token),
        ..Payment::new(PaymentMethodData::Wallet(data), PaymentMethod::Wallet)
    }
}

fn apple_pay_data() -> ApplePayPredecryptData {
    ApplePayPredecryptData {
        application_primary_account_number: card_number("4242424242424242"),
        application_expiration_month: secret("12"),
        application_expiration_year: secret("2030"),
        payment_data: ApplePayCryptogramData {
            online_payment_cryptogram: secret("cryptogram"),
            eci_indicator: Some("5".to_string()),
        },
        device_manufacturer_identifier: None,
    }
}

fn apple_pay_wallet() -> WalletData {
    WalletData::ApplePay(ApplePayWalletData {
        payment_data: ApplePayPaymentData::Decrypted(apple_pay_data()),
        payment_method: ApplepayPaymentMethod {
            display_name: "Visa 4242".to_string(),
            network: "Visa".to_string(),
            pm_type: "debit".to_string(),
        },
        transaction_identifier: "transaction".to_string(),
    })
}

fn apple_pay() -> Payment {
    wallet(
        apple_pay_wallet(),
        PaymentMethodToken::ApplePayDecrypt(Box::new(apple_pay_data())),
    )
}

/// Decrypted Google Pay. `authenticated` is `assurance_details.card_holder_authenticated`.
fn google_pay(authenticated: Option<bool>, cryptogram: Option<&str>) -> Payment {
    let data = GPayPredecryptData {
        auth_method: None,
        card_exp_month: secret("12"),
        card_exp_year: secret("2030"),
        application_primary_account_number: card_number("4242424242424242"),
        cryptogram: cryptogram.map(secret),
        eci_indicator: None,
    };
    wallet(
        WalletData::GooglePay(GooglePayWalletData {
            pm_type: "CARD".to_string(),
            description: "Visa 4242".to_string(),
            info: GooglePayPaymentMethodInfo {
                card_network: "VISA".to_string(),
                card_details: "4242".to_string(),
                assurance_details: authenticated.map(|card_holder_authenticated| {
                    GooglePayAssuranceDetails {
                        card_holder_authenticated,
                        account_verified: true,
                    }
                }),
                card_funding_source: None,
            },
            tokenization_data: GpayTokenizationData::Decrypted(data.clone()),
        }),
        PaymentMethodToken::GooglePayDecrypt(Box::new(data)),
    )
}

/// A wallet already exchanged for a Stripe token (`/v1/tokens`).
fn tokenized(payment: Payment) -> Payment {
    Payment {
        token: Some(PaymentMethodToken::Token(secret("tok_123"))),
        ..payment
    }
}

/// A merchant-initiated charge of a stored mandate.
fn saved(method: PaymentMethod, method_type: Option<PaymentMethodType>) -> Payment {
    Payment {
        method_type,
        mandate: Some(MandateReferenceId::ConnectorMandateId(
            ConnectorMandateReferenceId::new(
                Some("pm_123".to_string()),
                None,
                None,
                None,
                None,
                None,
            ),
        )),
        ..Payment::new(PaymentMethodData::MandatePayment, method)
    }
}

fn saved_card() -> Payment {
    saved(PaymentMethod::Card, None)
}

fn network_transaction_id() -> Payment {
    Payment {
        mandate: Some(MandateReferenceId::NetworkMandateId(NetworkMandateIdRef {
            network_transaction_id: "ntid_123".to_string(),
            transaction_link_id: None,
        })),
        ..Payment::new(
            PaymentMethodData::CardDetailsForNetworkTransactionId(
                CardDetailsForNetworkTransactionId {
                    card_number: card_number("4000000000000150"),
                    card_exp_month: secret("12"),
                    card_exp_year: secret("2030"),
                    ..Default::default()
                },
            ),
            PaymentMethod::Card,
        )
    }
}

/// The AFT part of a request, as the merchant sends it.
#[derive(Clone)]
struct Aft {
    flag: Option<bool>,
    sender: Option<Value>,
    recipient: Option<Value>,
    category: Option<&'static str>,
    customer_date_of_birth: Option<time::Date>,
}

impl Aft {
    /// Every AFT field, with the flag set and no crypto category (a fiat deposit).
    fn deposit() -> Self {
        Self {
            flag: Some(true),
            sender: Some(sender()),
            recipient: Some(recipient()),
            category: None,
            customer_date_of_birth: None,
        }
    }

    fn with_sender(sender: Value) -> Self {
        Self {
            sender: Some(sender),
            ..Self::deposit()
        }
    }

    fn with_recipient(recipient: Value) -> Self {
        Self {
            recipient: Some(recipient),
            ..Self::deposit()
        }
    }
}

fn sender() -> Value {
    json!({
        "type": "individual", "first_name": "Jane", "last_name": "Doe",
        "date_of_birth": "1990-06-15", "email": "jane@example.com",
        "phone": {"number": "7700900456", "country_code": "+44"},
        "address": {
            "line1": "10 Rue de Rivoli", "line2": "Apt 2", "line3": "never sent",
            "city": "Paris", "state": "IDF", "zip": "75001", "country": "FR"
        }
    })
}

fn recipient() -> Value {
    json!({
        "account": {"type": "wallet", "wallet_id": "ACCT123"},
        "phone_number": "+447700900123", "email": "janet@example.com",
        "date_of_birth": "1985-12-01", "address": recipient_address()
    })
}

fn recipient_address() -> Value {
    json!({
        "first_name": "Janet", "last_name": "Roe", "line1": "1 Main St", "line2": "Floor 3",
        "line3": "never sent", "city": "Dublin", "state": "Leinster", "zip": "D01", "country": "IE"
    })
}

/// `object` with some of its fields replaced.
fn with(mut object: Value, fields: Value) -> Value {
    if let (Some(object), Value::Object(fields)) = (object.as_object_mut(), fields) {
        object.extend(fields);
    }
    object
}

fn router_data<F, Req>(
    payment: &Payment,
    request: Req,
) -> RouterData<F, Req, PaymentsResponseData> {
    let billing: Address = serde_json::from_value(json!({
        "address": {
            "first_name": "Jane", "last_name": "Doe", "line1": "10 Rue de Rivoli",
            "city": "Paris", "zip": "75001", "country": "FR"
        },
        "email": "jane@example.com"
    }))
    .unwrap();
    RouterData {
        flow: PhantomData,
        merchant_id: id_type::MerchantId::default(),
        customer_id: None,
        connector_customer: None,
        connector: "stripe".to_string(),
        payment_id: "pay_123".to_string(),
        attempt_id: "pay_123_1".to_string(),
        tenant_id: id_type::TenantId::try_from_string("public".to_string()).unwrap(),
        status: AttemptStatus::Pending,
        payment_method: payment.method,
        payment_method_type: payment.method_type,
        connector_auth_type: ConnectorAuthType::HeaderKey {
            api_key: secret("sk_test_dummy"),
        },
        description: None,
        address: PaymentAddress::new(None, None, Some(billing), None),
        auth_type: common_enums::AuthenticationType::NoThreeDs,
        connector_meta_data: None,
        connector_wallets_details: None,
        amount_captured: None,
        access_token: None,
        session_token: None,
        reference_id: None,
        payment_method_token: payment.token.clone(),
        recurring_mandate_payment_data: payment.mandate.as_ref().map(|_| {
            RecurringMandatePaymentData {
                payment_method_type: payment.method_type,
                original_payment_authorized_amount: None,
                original_payment_authorized_currency: None,
                mandate_metadata: None,
            }
        }),
        preprocessing_id: None,
        payment_method_balance: None,
        connector_api_version: None,
        request,
        response: Err(ErrorResponse::default()),
        connector_request_reference_id: String::new(),
        #[cfg(feature = "payouts")]
        payout_method_data: None,
        #[cfg(feature = "payouts")]
        quote_id: None,
        test_mode: None,
        connector_http_status_code: None,
        external_latency: None,
        apple_pay_flow: None,
        frm_metadata: None,
        dispute_id: None,
        refund_id: None,
        payout_id: None,
        connector_response: None,
        payment_method_status: None,
        minor_amount_captured: None,
        minor_amount_capturable: None,
        authorized_amount: None,
        integrity_check: Ok(()),
        accept_amount_mismatch: None,
        additional_merchant_data: None,
        header_payload: None,
        connector_mandate_request_reference_id: None,
        l2_l3_data: None,
        authentication_id: None,
        psd2_sca_exemption_type: None,
        raw_connector_response: None,
        is_payment_id_from_merchant: None,
        customer_document_details: None,
        customer_date_of_birth: None,
        feature_data: None,
        sender_payment_instrument_id: None,
        connector_returned_payment_method_details: None,
    }
}

fn authorize_data(payment: Payment, aft: &Aft) -> PaymentsAuthorizeRouterData {
    let is_saved = matches!(
        payment.mandate,
        Some(MandateReferenceId::ConnectorMandateId(_) | MandateReferenceId::NetworkMandateId(_))
    );
    let request = PaymentsAuthorizeData {
        payment_method_data: payment.data.clone(),
        amount: 10000,
        minor_amount: MinorUnit::new(10000),
        order_tax_amount: None,
        email: None,
        customer_name: None,
        currency: common_enums::Currency::EUR,
        confirm: true,
        capture_method: Some(common_enums::CaptureMethod::Automatic),
        router_return_url: Some(secret("https://example.com/return")),
        router_notification_url: None,
        webhook_url: None,
        complete_authorize_url: None,
        setup_future_usage: None,
        mandate_id: payment.mandate.clone().map(|reference| MandateIds {
            mandate_id: None,
            mandate_reference_id: Some(reference),
        }),
        off_session: is_saved.then_some(true),
        customer_acceptance: None,
        setup_mandate_details: None,
        browser_info: None,
        order_details: None,
        order_category: None,
        session_token: None,
        enrolled_for_3ds: false,
        related_transaction_id: None,
        payment_experience: None,
        payment_method_type: None,
        surcharge_details: None,
        customer_id: None,
        request_incremental_authorization: false,
        metadata: None,
        authentication_data: None,
        ucs_authentication_data: None,
        force_3ds_challenge: None,
        request_extended_authorization: None,
        split_payments: None,
        guest_customer: None,
        merchant_order_reference_id: None,
        integrity_object: None,
        shipping_cost: None,
        additional_payment_method_data: None,
        merchant_account_id: None,
        merchant_config_currency: None,
        connector_testing_data: None,
        order_id: None,
        locale: None,
        payment_channel: None,
        enable_partial_authorization: None,
        enable_overcapture: None,
        is_stored_credential: None,
        mit_category: None,
        billing_descriptor: None,
        tokenization: None,
        partner_merchant_identifier_details: None,
        feature_metadata: None,
        installment_details: None,
        connector_intent_metadata: aft.category.map(|category| {
            serde_json::from_value(json!({"stripe": {"digital_asset_category": category}})).unwrap()
        }),
        is_account_funded_transaction: aft.flag,
        recipient_details: aft
            .recipient
            .clone()
            .map(|recipient| serde_json::from_value::<RecipientDetails>(recipient).unwrap()),
        sender_details: aft
            .sender
            .clone()
            .map(|sender| serde_json::from_value::<SenderDetails>(sender).unwrap()),
        business_country: None,
        enable_avs_check: None,
        enable_account_name_verification: None,
    };
    RouterData {
        customer_date_of_birth: aft.customer_date_of_birth.map(Secret::new),
        ..router_data(&payment, request)
    }
}

/// Every `stripe-version` header of a request.
fn versions<F, Req>(data: &RouterData<F, Req, PaymentsResponseData>) -> TestResult<Vec<String>>
where
    Stripe: ConnectorIntegration<F, Req, PaymentsResponseData>,
{
    Ok(Stripe::new()
        .get_headers(data, &Connectors::default())?
        .into_iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("stripe-version"))
        .map(|(_, value)| match value {
            Maskable::Masked(value) => value.peek().clone(),
            Maskable::Normal(value) => value,
        })
        .collect())
}

fn raw_body(data: &PaymentsAuthorizeRouterData) -> TestResult<String> {
    let request = Stripe::new().get_request_body(data, &Connectors::default())?;
    Ok(request.get_inner_value().peek().clone())
}

/// Runs the connector and decodes what it would send.
fn authorize(payment: Payment, aft: &Aft) -> TestResult<Sent> {
    let data = authorize_data(payment, aft);
    Ok(Sent {
        body: decode(&raw_body(&data)?),
        versions: versions(&data)?,
    })
}

fn decode(raw_body: &str) -> Body {
    let pairs: Vec<(String, String)> = serde_urlencoded::from_str(raw_body).unwrap();
    let body: Body = pairs.iter().cloned().collect();
    assert_eq!(body.len(), pairs.len(), "a key is sent twice: {raw_body}");
    body
}

fn sync_data(flag: Option<bool>) -> RouterData<PSync, PaymentsSyncData, PaymentsResponseData> {
    router_data(
        &card(),
        PaymentsSyncData {
            connector_transaction_id: ResponseId::ConnectorTransactionId("pi_123".to_string()),
            is_account_funded_transaction: flag,
            ..Default::default()
        },
    )
}

fn body<const N: usize>(fields: [(&str, &str); N]) -> Body {
    fields
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn merge(bodies: impl IntoIterator<Item = Body>) -> Body {
    bodies.into_iter().flatten().collect()
}

/// Fields every Authorize and Charge request carries.
fn common_body() -> Body {
    body([
        ("amount", "10000"),
        ("currency", "EUR"),
        ("metadata[order_id]", ""),
        ("return_url", "https://example.com/return"),
        ("confirm", "true"),
        ("capture_method", "automatic"),
        ("expand[0]", "latest_charge"),
    ])
}

fn authorize_body() -> Body {
    merge([
        common_body(),
        body([
            (
                "payment_method_data[billing_details][email]",
                "jane@example.com",
            ),
            (
                "payment_method_data[billing_details][address][country]",
                "FR",
            ),
            ("payment_method_data[billing_details][name]", "Jane Doe"),
            (
                "payment_method_data[billing_details][address][city]",
                "Paris",
            ),
            (
                "payment_method_data[billing_details][address][line1]",
                "10 Rue de Rivoli",
            ),
            (
                "payment_method_data[billing_details][address][postal_code]",
                "75001",
            ),
            ("payment_method_data[type]", "card"),
        ]),
    ])
}

fn raw_card_body(number: &str) -> Body {
    merge([
        authorize_body(),
        body([
            ("payment_method_data[card][number]", number),
            ("payment_method_data[card][exp_month]", "12"),
            ("payment_method_data[card][exp_year]", "2030"),
            (
                "payment_method_options[card][request_three_d_secure]",
                "automatic",
            ),
            ("payment_method_types[0]", "card"),
        ]),
    ])
}

fn card_body() -> Body {
    merge([
        raw_card_body("4000000000000150"),
        body([("payment_method_data[card][cvc]", "123")]),
    ])
}

fn network_token_body(tokenization_method: &str) -> Body {
    merge([
        authorize_body(),
        body([
            ("payment_method_data[card][exp_month]", "12"),
            ("payment_method_data[card][exp_year]", "2030"),
            ("payment_method_data[card][last4]", "4242"),
            (
                "payment_method_data[card][network_token][number]",
                "4242424242424242",
            ),
            ("payment_method_data[card][network_token][exp_month]", "12"),
            ("payment_method_data[card][network_token][exp_year]", "2030"),
            (TOKENIZATION_METHOD, tokenization_method),
            (
                "payment_method_options[card][network_token][cryptogram]",
                "cryptogram",
            ),
            ("payment_method_types[0]", "card"),
        ]),
    ])
}

fn apple_pay_body() -> Body {
    merge([
        network_token_body("apple_pay"),
        body([(
            "payment_method_options[card][network_token][electronic_commerce_indicator]",
            "05",
        )]),
    ])
}

fn saved_payment_method_body() -> Body {
    merge([
        common_body(),
        body([
            ("payment_method", "pm_123"),
            ("off_session", "true"),
            ("payment_method_types[0]", "card"),
        ]),
    ])
}

/// Every AFT field of [`Aft::deposit`], written out in full so that a typo in a key shows here.
fn aft_body() -> Body {
    body([
        ("payment_details[money_services][transaction_type]", "account_funding"),
        ("payment_details[money_services][account_funding][sender_details][given_name]", "Jane"),
        ("payment_details[money_services][account_funding][sender_details][surname]", "Doe"),
        ("payment_details[money_services][account_funding][sender_details][email]", "jane@example.com"),
        ("payment_details[money_services][account_funding][sender_details][phone]", "+447700900456"),
        ("payment_details[money_services][account_funding][sender_details][address][line1]", "10 Rue de Rivoli"),
        ("payment_details[money_services][account_funding][sender_details][address][line2]", "Apt 2"),
        ("payment_details[money_services][account_funding][sender_details][address][city]", "Paris"),
        ("payment_details[money_services][account_funding][sender_details][address][state]", "IDF"),
        ("payment_details[money_services][account_funding][sender_details][address][postal_code]", "75001"),
        ("payment_details[money_services][account_funding][sender_details][address][country]", "FR"),
        ("payment_details[money_services][account_funding][sender_details][date_of_birth][day]", "15"),
        ("payment_details[money_services][account_funding][sender_details][date_of_birth][month]", "6"),
        ("payment_details[money_services][account_funding][sender_details][date_of_birth][year]", "1990"),
        ("payment_details[money_services][beneficiary_details][given_name]", "Janet"),
        ("payment_details[money_services][beneficiary_details][surname]", "Roe"),
        ("payment_details[money_services][beneficiary_details][email]", "janet@example.com"),
        ("payment_details[money_services][beneficiary_details][phone]", "+447700900123"),
        ("payment_details[money_services][beneficiary_details][address][line1]", "1 Main St"),
        ("payment_details[money_services][beneficiary_details][address][line2]", "Floor 3"),
        ("payment_details[money_services][beneficiary_details][address][city]", "Dublin"),
        ("payment_details[money_services][beneficiary_details][address][state]", "Leinster"),
        ("payment_details[money_services][beneficiary_details][address][postal_code]", "D01"),
        ("payment_details[money_services][beneficiary_details][address][country]", "IE"),
        ("payment_details[money_services][beneficiary_details][date_of_birth][day]", "1"),
        ("payment_details[money_services][beneficiary_details][date_of_birth][month]", "12"),
        ("payment_details[money_services][beneficiary_details][date_of_birth][year]", "1985"),
        ("payment_details[money_services][beneficiary_details][account_reference]", "ACCT123"),
    ])
}

fn sent(body: Body, version: &str) -> Sent {
    Sent {
        body,
        versions: vec![version.to_string()],
    }
}

/// An AFT request: the ordinary body plus every AFT field, on the AFT API version.
fn sent_as_aft(ordinary_body: Body) -> Sent {
    sent(merge([ordinary_body, aft_body()]), AFT_VERSION)
}

fn aft_value(sent: &Sent, party: &str, field: &str) -> Option<String> {
    sent.body.get(&format!("{party}{field}")).cloned()
}

fn missing_field(result: TestResult<Sent>) -> String {
    match result.unwrap_err().current_context() {
        ConnectorError::MissingRequiredField { field_name } => field_name.to_string(),
        other => panic!("expected a missing field error, got {other:?}"),
    }
}

fn not_supported(result: TestResult<Sent>) -> String {
    let error = result.unwrap_err();
    match error.current_context() {
        ConnectorError::NotSupported { .. } => error.current_context().to_string(),
        other => panic!("expected a not supported error, got {other:?}"),
    }
}

fn invalid_data_format(result: TestResult<Sent>) -> String {
    match result.unwrap_err().current_context() {
        ConnectorError::InvalidDataFormat { field_name } => field_name.to_string(),
        other => panic!("expected an invalid data format error, got {other:?}"),
    }
}

#[test]
fn card_aft_sends_every_field() {
    assert_eq!(
        authorize(card(), &Aft::deposit()).unwrap(),
        sent_as_aft(card_body())
    );
}

#[test]
fn wallet_aft_sends_the_decrypted_token_and_every_field() {
    for (name, payment, body) in [
        ("apple pay", apple_pay(), apple_pay_body()),
        (
            "google pay, cardholder authenticated",
            google_pay(Some(true), Some("cryptogram")),
            network_token_body("google_pay_dpan"),
        ),
        (
            "google pay, no assurance details",
            google_pay(None, Some("cryptogram")),
            network_token_body("google_pay_dpan"),
        ),
        (
            "google pay, cardholder not authenticated",
            google_pay(Some(false), Some("cryptogram")),
            network_token_body("google_pay_ecommerce_token"),
        ),
        (
            "google pay, no cryptogram",
            google_pay(Some(false), None),
            raw_card_body("4242424242424242"),
        ),
    ] {
        assert_eq!(
            authorize(payment, &Aft::deposit()).unwrap(),
            sent_as_aft(body),
            "{name}"
        );
    }
}

/// A wallet exchanged for a Stripe token is still an AFT, and is pinned to cards too.
#[test]
fn tokenized_wallet_aft_is_pinned_to_cards() {
    for wallet in [apple_pay(), google_pay(Some(false), Some("cryptogram"))] {
        assert_eq!(
            authorize(tokenized(wallet), &Aft::deposit()).unwrap(),
            sent_as_aft(merge([
                authorize_body(),
                body([
                    ("payment_method_data[card][token]", "tok_123"),
                    ("payment_method_types[0]", "card"),
                ]),
            ]))
        );
    }
}

#[test]
fn saved_payment_method_aft_sends_every_field() {
    for payment in [
        saved(PaymentMethod::Card, None),
        saved(PaymentMethod::Card, Some(PaymentMethodType::Credit)),
        saved(PaymentMethod::Card, Some(PaymentMethodType::Debit)),
        #[cfg(feature = "v2")]
        saved(PaymentMethod::Card, Some(PaymentMethodType::Card)),
        saved(PaymentMethod::Wallet, Some(PaymentMethodType::ApplePay)),
        saved(PaymentMethod::Wallet, Some(PaymentMethodType::GooglePay)),
    ] {
        let method_type = payment.method_type;
        assert_eq!(
            authorize(payment, &Aft::deposit()).unwrap(),
            sent_as_aft(saved_payment_method_body()),
            "{method_type:?}"
        );
    }
}

#[test]
fn network_transaction_id_aft_sends_every_field() {
    assert_eq!(
        authorize(network_transaction_id(), &Aft::deposit()).unwrap(),
        sent_as_aft(merge([
            common_body(),
            body([
                ("payment_method_data[type]", "card"),
                ("payment_method_data[card][number]", "4000000000000150"),
                ("payment_method_data[card][exp_month]", "12"),
                ("payment_method_data[card][exp_year]", "2030"),
                (
                    "payment_method_options[card][mit_exemption][network_transaction_id]",
                    "ntid_123",
                ),
                ("off_session", "true"),
                ("payment_method_types[0]", "card"),
            ]),
        ]))
    );
}

#[test]
fn instant_buy_adds_the_crypto_category() {
    for category in ["stablecoin", "blockchain_native", "nft", "other_non_fiat"] {
        let aft = Aft {
            category: Some(category),
            ..Aft::deposit()
        };
        let with_category =
            |ordinary_body| sent_as_aft(merge([ordinary_body, body([(CATEGORY, category)])]));
        assert_eq!(authorize(card(), &aft).unwrap(), with_category(card_body()));
        assert_eq!(
            authorize(saved_card(), &aft).unwrap(),
            with_category(saved_payment_method_body())
        );
    }
}

/// Full sender, recipient and category data without the flag is an ordinary payment. The expected
/// bodies were captured from the connector before it knew about AFTs.
#[test]
fn without_the_flag_nothing_changes() {
    for flag in [None, Some(false)] {
        let aft = Aft {
            flag,
            category: Some("blockchain_native"),
            ..Aft::deposit()
        };
        // This route leaves `payment_method_types` out for a decrypted Apple Pay token; Prism
        // sends `card`. An AFT sends `card` on both.
        let mut ordinary_apple_pay_body = apple_pay_body();
        ordinary_apple_pay_body.remove("payment_method_types[0]");
        let tokenized_body = || {
            merge([
                authorize_body(),
                body([("payment_method_data[card][token]", "tok_123")]),
            ])
        };
        for (name, payment, body) in [
            ("card", card(), card_body()),
            ("apple pay", apple_pay(), ordinary_apple_pay_body),
            (
                "google pay, cardholder not authenticated",
                google_pay(Some(false), Some("cryptogram")),
                network_token_body("google_pay_dpan"),
            ),
            ("apple pay token", tokenized(apple_pay()), tokenized_body()),
            ("saved card", saved_card(), saved_payment_method_body()),
        ] {
            assert_eq!(
                authorize(payment, &aft).unwrap(),
                sent(body, DEFAULT_VERSION),
                "{name}"
            );
        }
    }
}

/// Core fills `sender_details` from the billing address on every payment that has one.
#[test]
fn sender_filled_from_billing_is_not_an_aft() {
    let aft = Aft {
        flag: None,
        sender: Some(json!({
            "type": "individual", "first_name": "Jane", "last_name": "Doe",
            "address": {"line1": "10 Rue de Rivoli", "city": "Paris", "zip": "75001", "country": "FR"}
        })),
        recipient: None,
        category: None,
        customer_date_of_birth: None,
    };
    assert_eq!(
        authorize(card(), &aft).unwrap(),
        sent(card_body(), DEFAULT_VERSION)
    );
}

#[test]
fn sync_uses_the_aft_version_only_for_an_aft() {
    for (flag, version) in [
        (Some(true), AFT_VERSION),
        (Some(false), DEFAULT_VERSION),
        (None, DEFAULT_VERSION),
    ] {
        assert_eq!(versions(&sync_data(flag)).unwrap(), [version], "{flag:?}");
    }
}

#[test]
fn both_parties_and_their_names_are_required() {
    let with_address =
        |address| Aft::with_recipient(with(recipient(), json!({"address": address})));
    for (aft, field_name) in [
        (
            Aft {
                sender: None,
                ..Aft::deposit()
            },
            "sender_details",
        ),
        (
            Aft::with_sender(with(sender(), json!({"first_name": null}))),
            "sender_details.first_name",
        ),
        (
            Aft::with_sender(with(sender(), json!({"last_name": "  "}))),
            "sender_details.last_name",
        ),
        (
            Aft {
                recipient: None,
                ..Aft::deposit()
            },
            "recipient_details",
        ),
        (
            with_address(Value::Null),
            "recipient_details.address.first_name",
        ),
        (
            with_address(with(recipient_address(), json!({"first_name": " "}))),
            "recipient_details.address.first_name",
        ),
        (
            with_address(with(recipient_address(), json!({"last_name": null}))),
            "recipient_details.address.last_name",
        ),
    ] {
        for payment in [card(), saved_card()] {
            assert_eq!(missing_field(authorize(payment, &aft)), field_name);
        }
    }
}

#[test]
fn only_the_names_are_required() {
    let aft = Aft {
        sender: Some(json!({"type": "individual", "first_name": "Jane", "last_name": "Doe"})),
        recipient: Some(json!({"address": {"first_name": "Janet", "last_name": "Roe"}})),
        ..Aft::deposit()
    };
    assert_eq!(
        authorize(card(), &aft).unwrap(),
        sent(minimal_aft_card_body(), AFT_VERSION)
    );
}

fn minimal_aft_card_body() -> Body {
    merge([
        card_body(),
        body([
            (TRANSACTION_TYPE, "account_funding"),
            (&format!("{SENDER}[given_name]"), "Jane"),
            (&format!("{SENDER}[surname]"), "Doe"),
            (&format!("{BENEFICIARY}[given_name]"), "Janet"),
            (&format!("{BENEFICIARY}[surname]"), "Roe"),
        ]),
    ])
}

/// Stripe answers 400 to an empty string, so blank values are left out like missing ones.
#[test]
fn blank_values_are_never_sent() {
    for blank in ["", "   "] {
        let address = json!({
            "line1": blank, "line2": blank, "line3": blank, "city": blank, "state": blank,
            "zip": blank
        });
        let aft = Aft {
            sender: Some(json!({
                "type": "individual", "first_name": "Jane", "last_name": "Doe",
                "phone": {"number": blank, "country_code": "+44"}, "address": address
            })),
            recipient: Some(json!({
                "account": {"type": "wallet", "wallet_id": blank}, "phone_number": blank,
                "address": with(address, json!({"first_name": "Janet", "last_name": "Roe"}))
            })),
            ..Aft::deposit()
        };
        assert_eq!(
            authorize(card(), &aft).unwrap(),
            sent(minimal_aft_card_body(), AFT_VERSION),
            "{blank:?}"
        );
    }
}

#[test]
fn sender_phone_gets_one_plus_and_the_country_code() {
    for (country_code, number, expected) in [
        (Some("+44"), "7700900456", "+447700900456"),
        (Some("44"), "7700900456", "+447700900456"),
        (Some("0044"), "7700900456", "+447700900456"),
        (Some(" +44 "), " 7700900456 ", "+447700900456"),
        (Some("+44"), "+447700900456", "+447700900456"),
        (None, "+447700900456", "+447700900456"),
        (None, "7700900456", "7700900456"),
        (Some(""), "7700900456", "7700900456"),
    ] {
        let phone = json!({"phone": {"number": number, "country_code": country_code}});
        let aft = Aft::with_sender(with(sender(), phone));
        assert_eq!(
            aft_value(&authorize(card(), &aft).unwrap(), SENDER, "[phone]").as_deref(),
            Some(expected),
            "{country_code:?} {number}"
        );
    }
}

#[test]
fn sender_date_of_birth_falls_back_to_the_customer() {
    let customer = Some(time::macros::date!(1970 - 01 - 31));
    let without_date = || with(sender(), json!({"date_of_birth": null}));
    for (aft, expected) in [
        (
            Aft {
                customer_date_of_birth: customer,
                ..Aft::deposit()
            },
            [Some("15"), Some("6"), Some("1990")],
        ),
        (
            Aft {
                customer_date_of_birth: customer,
                ..Aft::with_sender(without_date())
            },
            [Some("31"), Some("1"), Some("1970")],
        ),
        (Aft::with_sender(without_date()), [None, None, None]),
    ] {
        for payment in [card(), saved_card()] {
            let sent = authorize(payment, &aft).unwrap();
            let date = ["day", "month", "year"]
                .map(|part| aft_value(&sent, SENDER, &format!("[date_of_birth][{part}]")));
            assert_eq!(date.each_ref().map(Option::as_deref), expected);
        }
    }
}

#[test]
fn account_reference_takes_any_account_except_a_card_number() {
    let with_account =
        |account| Aft::with_recipient(with(recipient(), json!({"account": account})));
    for (account, expected) in [
        (json!({"type": "wallet", "wallet_id": "wallet"}), "wallet"),
        (
            json!({"type": "email", "email": "jane@example.com"}),
            "jane@example.com",
        ),
        (
            json!({"type": "phone", "phone_number": "+447700900456"}),
            "+447700900456",
        ),
        (
            json!({"type": "social_network", "social_network_id": "jane.doe"}),
            "jane.doe",
        ),
        (
            json!({"type": "bank_account", "bank_account_type": "iban", "iban": "GB29NWBK60161331926819"}),
            "GB29NWBK60161331926819",
        ),
        (
            json!({"type": "bank_account", "bank_account_type": "routing_number",
                "account_number": "000123456789", "routing_number": "110000000"}),
            "000123456789",
        ),
        (
            json!({"type": "bank_account", "bank_account_type": "bic",
                "account_number": "000123456789", "bic": "HBUKGB4B"}),
            "000123456789",
        ),
        (
            json!({"type": "bank_account", "bank_account_type": "account_number",
                "account_number": "000123456789"}),
            "000123456789",
        ),
        (
            json!({"type": "bank_account", "bank_account_type": "truncated_pan",
                "card_isin": "424242", "last4": "4242"}),
            "4242424242",
        ),
    ] {
        let sent = authorize(card(), &with_account(account)).unwrap();
        assert_eq!(
            aft_value(&sent, BENEFICIARY, "[account_reference]").as_deref(),
            Some(expected)
        );
    }

    let card_account = json!({"type": "card", "card_number": "4242424242424242"});
    assert_eq!(
        not_supported(authorize(card(), &with_account(card_account))),
        "a card number as a recipient account identifier is not supported by stripe"
    );
}

#[test]
fn truncated_card_number_is_only_the_first_six_and_last_four_digits() {
    let truncated = |card_isin: &str, last4: &str| {
        let account = json!({"type": "bank_account", "bank_account_type": "truncated_pan",
            "card_isin": card_isin, "last4": last4});
        authorize(
            card(),
            &Aft::with_recipient(with(recipient(), json!({"account": account}))),
        )
    };

    let sent = truncated("400000", "0150").unwrap();
    assert_eq!(
        aft_value(&sent, BENEFICIARY, "[account_reference]").as_deref(),
        Some("4000000150")
    );

    const CARD_ISIN: &str = "recipient_details.account.card_isin";
    const LAST4: &str = "recipient_details.account.last4";
    for (card_isin, last4, field_name) in [
        // Joined, these would be a full 16-digit card number.
        ("424242424242", "4242", CARD_ISIN),
        ("42424", "4242", CARD_ISIN),
        ("4242424", "4242", CARD_ISIN),
        ("42424a", "4242", CARD_ISIN),
        // Not trimmed.
        (" 424242", "4242", CARD_ISIN),
        ("", "4242", CARD_ISIN),
        ("424242", "424", LAST4),
        ("424242", "42424", LAST4),
        // The card_isin is checked first.
        ("42424", "424", CARD_ISIN),
    ] {
        assert_eq!(
            invalid_data_format(truncated(card_isin, last4)),
            field_name,
            "{card_isin:?} {last4:?}"
        );
    }
}

#[test]
fn account_funding_data_debug_shows_no_personal_values() {
    let data = authorize_data(card(), &Aft::deposit());
    let account_funding = PaymentIntentRequest::try_from((&data, MinorUnit::new(10000)))
        .unwrap()
        .account_funding
        .unwrap();
    let debug = format!("{account_funding:?}");

    for value in [
        "Jane",
        "Doe",
        "Janet",
        "Roe",
        "jane@example.com",
        "janet@example.com",
        "+447700900456",
        "+447700900123",
        "1990",
        "1985",
        "10 Rue de Rivoli",
        "1 Main St",
        "ACCT123",
    ] {
        assert!(
            !debug.contains(value),
            "{value} appears in the Debug output"
        );
    }
}

#[test]
fn company_sender_is_not_supported() {
    let aft = Aft::with_sender(json!({"type": "corporate", "company_name": "Example Trading Ltd"}));
    for payment in [card(), saved_card()] {
        assert_eq!(
            not_supported(authorize(payment, &aft)),
            "a company as the sender of an account funding transaction is not supported by stripe"
        );
    }
}

#[test]
fn other_payment_methods_are_not_supported() {
    let ordinary = Aft {
        flag: None,
        ..Aft::deposit()
    };
    for payment in [
        Payment::new(
            PaymentMethodData::PayLater(PayLaterData::KlarnaRedirect {}),
            PaymentMethod::PayLater,
        ),
        Payment::new(
            PaymentMethodData::BankRedirect(BankRedirectData::Ideal { bank_name: None }),
            PaymentMethod::BankRedirect,
        ),
        saved(PaymentMethod::PayLater, Some(PaymentMethodType::Klarna)),
        saved(PaymentMethod::BankDebit, Some(PaymentMethodType::Sepa)),
    ] {
        let name = format!("{:?} {:?}", payment.method, payment.method_type);
        assert!(
            authorize(payment.clone(), &ordinary).is_ok(),
            "works without the flag: {name}"
        );
        assert_eq!(
            not_supported(authorize(payment, &Aft::deposit())),
            "this payment method for an account funding transaction is not supported by stripe",
            "{name}"
        );
    }
}

fn response(status_code: u16, body: Value) -> Response {
    Response {
        headers: None,
        response: body.to_string().into_bytes().into(),
        status_code,
    }
}

/// A PaymentIntent as the AFT API version returns it, from the Stripe sandbox.
fn payment_intent(fields: Value) -> Value {
    let party = json!({
        "address": {"city": "Paris", "country": "FR", "line1": "10 Rue de Rivoli", "postal_code": "75001"},
        "date_of_birth": {"day": 15, "month": 6, "year": 1990},
        "email": "jane@example.com", "given_name": "Jane", "phone": "+447700900456", "surname": "Doe"
    });
    let mut intent = json!({
        "id": "pi_123", "object": "payment_intent", "agent_details": null,
        "allowed_payment_method_types": null, "amount": 10000, "amount_capturable": 0,
        "amount_details": {"surcharge": {}, "tip": {}}, "automatic_payment_methods": null,
        "capture_method": "automatic", "confirmation_method": "automatic", "created": 1797523229,
        "currency": "eur", "customer": null, "customer_account": null, "last_payment_error": null,
        "livemode": false, "managed_payments": {"enabled": false}, "metadata": {},
        "payment_details": {
            "customer_reference": null,
            "money_services": {
                "account_funding": {"sender_details": party},
                "beneficiary_details": party,
                "transaction_type": "account_funding"
            },
            "order_reference": null
        },
        "payment_method": "pm_123",
        "payment_method_options": {"card": {
            "installments": null, "mandate_options": null, "network": null,
            "request_three_d_secure": "automatic"
        }},
        "payment_method_types": ["card"], "payment_record": null, "setup_future_usage": null
    });
    if let (Some(intent), Value::Object(fields)) = (intent.as_object_mut(), fields) {
        intent.extend(fields);
    }
    intent
}

#[test]
fn aft_responses_are_understood() {
    let succeeded = payment_intent(json!({
        "status": "succeeded", "amount_received": 10000, "next_action": null,
        "latest_charge": {
            "id": "ch_123", "object": "charge", "amount": 10000, "amount_captured": 10000,
            "payment_method_details": {"type": "card", "card": {
                "account_funding": {"status": "enabled"}, "amount_authorized": 10000,
                "brand": "visa", "country": "US",
                "checks": {"address_line1_check": null, "address_postal_code_check": null, "cvc_check": "pass"},
                "exp_month": 12, "exp_year": 2030, "extended_authorization": {"status": "disabled"},
                "last4": "0150", "network": "visa", "network_transaction_id": "821228711611010",
                "overcapture": {"maximum_amount_capturable": 10000, "status": "unavailable"},
                "three_d_secure": null, "wallet": null
            }}
        }
    }));
    let requires_action = payment_intent(json!({
        "status": "requires_action", "amount_received": 0, "latest_charge": null,
        "next_action": {"type": "redirect_to_url", "redirect_to_url": {
            "return_url": "https://example.com/return",
            "url": "https://hooks.stripe.com/3d_secure_2/hosted"
        }}
    }));
    for (intent, status) in [
        (succeeded, AttemptStatus::Charged),
        (requires_action, AttemptStatus::AuthenticationPending),
    ] {
        let authorized = Stripe::new()
            .handle_response(
                &authorize_data(card(), &Aft::deposit()),
                None,
                response(200, intent.clone()),
            )
            .unwrap();
        assert_eq!(authorized.status, status);

        let synced = Stripe::new()
            .handle_response(&sync_data(Some(true)), None, response(200, intent))
            .unwrap();
        assert_eq!(synced.status, status);
    }
}

/// Extended authorization, overcapture and incremental authorization are Stripe's to refuse; the
/// caller must get its explanation.
#[test]
fn stripe_refusal_reaches_the_caller() {
    let message = "You cannot use extended authorization with account funding transactions.";
    let error = ConnectorIntegration::<Authorize, PaymentsAuthorizeData, PaymentsResponseData>::get_error_response(
        Stripe::new(),
        response(
            400,
            json!({"error": {
                "code": "payment_intent_invalid_parameter", "message": message,
                "type": "invalid_request_error"
            }}),
        ),
        None,
    )
    .unwrap();
    assert_eq!(error.code, "payment_intent_invalid_parameter");
    assert_eq!(error.message, message);
}
