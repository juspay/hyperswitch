//! Account Funding Transaction (AFT) data on the requests sent to the unified connector service.

use std::{marker::PhantomData, str::FromStr};

use api_models::payments::{ConnectorMetadata, RecipientDetails, StripeDigitalAssetCategory};
use common_enums::{AttemptStatus, PaymentMethod, PaymentMethodType};
use common_types::payments::{GPayPredecryptData, GpayTokenizationData};
use common_utils::{id_type, types::MinorUnit};
use hyperswitch_domain_models::{
    mandates::{ConnectorMandateReferenceId, MandateIds, MandateReferenceId},
    payment_address::PaymentAddress,
    payment_method_data::{
        Card, GooglePayAssuranceDetails, GooglePayPaymentMethodInfo, GooglePayWalletData,
        PaymentMethodData, WalletData,
    },
    router_data::{ConnectorAuthType, ErrorResponse, PaymentMethodToken, RouterData},
    router_flow_types::{Authorize, PSync},
    router_request_types::{PaymentsAuthorizeData, PaymentsSyncData, ResponseId},
    router_response_types::PaymentsResponseData,
};
use hyperswitch_masking::{PeekInterface, Secret};
use serde_json::{json, Value};

use super::payments_grpc::{
    self, google_wallet::payment_method_info::AssuranceDetails, payment_method,
    sender_details::SenderType, DigitalAssetCategory,
};
use crate::{
    core::unified_connector_service::build_unified_connector_service_payment_method,
    types::transformers::{ForeignFrom, ForeignTryFrom},
};

fn secret(value: &str) -> Secret<String> {
    Secret::new(value.to_string())
}

fn exposed(value: Option<&Secret<String>>) -> Option<&str> {
    value.map(|value| value.peek().as_str())
}

fn router_data<F, Req>(request: Req) -> RouterData<F, Req, PaymentsResponseData> {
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
        payment_method: PaymentMethod::Card,
        payment_method_type: None,
        connector_auth_type: ConnectorAuthType::NoKey,
        description: None,
        address: PaymentAddress::default(),
        auth_type: common_enums::AuthenticationType::NoThreeDs,
        connector_meta_data: None,
        connector_wallets_details: None,
        amount_captured: None,
        access_token: None,
        session_token: None,
        reference_id: None,
        payment_method_token: None,
        recurring_mandate_payment_data: None,
        preprocessing_id: None,
        payment_method_balance: None,
        connector_api_version: None,
        request,
        response: Err(ErrorResponse::default()),
        connector_request_reference_id: "pay_123_1".to_string(),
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

fn card() -> PaymentMethodData {
    PaymentMethodData::Card(Card {
        card_number: cards::CardNumber::from_str("4000000000000150").unwrap(),
        card_exp_month: secret("12"),
        card_exp_year: secret("2030"),
        card_cvc: secret("123"),
        ..Default::default()
    })
}

fn authorize_data(
    payment_method_data: PaymentMethodData,
    mandate: Option<MandateReferenceId>,
) -> PaymentsAuthorizeData {
    PaymentsAuthorizeData {
        payment_method_data,
        amount: 10000,
        minor_amount: MinorUnit::new(10000),
        order_tax_amount: None,
        email: None,
        customer_name: None,
        currency: common_enums::Currency::EUR,
        confirm: true,
        capture_method: None,
        router_return_url: None,
        router_notification_url: None,
        webhook_url: None,
        complete_authorize_url: None,
        setup_future_usage: None,
        mandate_id: mandate.map(|reference| MandateIds {
            mandate_id: None,
            mandate_reference_id: Some(reference),
        }),
        off_session: None,
        customer_acceptance: None,
        setup_mandate_details: None,
        browser_info: None,
        order_details: None,
        order_category: None,
        session_token: None,
        enrolled_for_3ds: false,
        related_transaction_id: None,
        payment_experience: None,
        payment_method_type: Some(PaymentMethodType::Credit),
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
        connector_intent_metadata: None,
        is_account_funded_transaction: None,
        recipient_details: None,
        sender_details: None,
        business_country: None,
        enable_avs_check: None,
        enable_account_name_verification: None,
    }
}

/// Turns `request` into an instant buy whose sender has no date of birth of their own.
fn account_funded(request: PaymentsAuthorizeData) -> PaymentsAuthorizeData {
    PaymentsAuthorizeData {
        is_account_funded_transaction: Some(true),
        sender_details: Some(
            serde_json::from_value(json!({
                "type": "individual", "first_name": "Jane", "last_name": "Doe"
            }))
            .unwrap(),
        ),
        recipient_details: Some(recipient(json!({
            "email": "jane@example.com", "date_of_birth": "1990-06-15"
        }))),
        connector_intent_metadata: Some(connector_metadata(json!({
            "stripe": {"digital_asset_category": "blockchain_native"}
        }))),
        ..request
    }
}

fn recipient(details: Value) -> RecipientDetails {
    serde_json::from_value(details).unwrap()
}

fn connector_metadata(metadata: Value) -> ConnectorMetadata {
    serde_json::from_value(metadata).unwrap()
}

fn saved_card() -> (PaymentMethodData, Option<MandateReferenceId>) {
    (
        PaymentMethodData::MandatePayment,
        Some(MandateReferenceId::ConnectorMandateId(
            ConnectorMandateReferenceId::new(
                Some("pm_123".to_string()),
                None,
                None,
                None,
                None,
                None,
            ),
        )),
    )
}

/// The AFT data of a payment request, whichever request type carries it.
#[derive(Debug, PartialEq)]
struct Sent {
    flag: Option<bool>,
    sender_first_name: Option<String>,
    sender_date_of_birth: Option<String>,
    recipient_email: Option<String>,
    recipient_date_of_birth: Option<String>,
    category: Option<i32>,
    customer_date_of_birth: Option<String>,
}

macro_rules! sent {
    ($request:expr) => {{
        let request = $request;
        let sender = request
            .sender_details
            .and_then(|details| details.sender_type)
            .map(|sender| match sender {
                SenderType::Individual(individual) => individual,
                SenderType::Corporate(_) => panic!("the sender is a person"),
            });
        let recipient = request.recipient_details;
        let peek = |value: Option<&Secret<String>>| exposed(value).map(ToString::to_string);
        Sent {
            flag: request.is_account_funding_transaction,
            sender_first_name: peek(sender.as_ref().and_then(|s| s.first_name.as_ref())),
            sender_date_of_birth: peek(sender.as_ref().and_then(|s| s.date_of_birth.as_ref())),
            recipient_email: peek(recipient.as_ref().and_then(|r| r.email.as_ref())),
            recipient_date_of_birth: peek(
                recipient.as_ref().and_then(|r| r.date_of_birth.as_ref()),
            ),
            category: request
                .additional_connector_details
                .and_then(|details| details.digital_asset_category),
            customer_date_of_birth: peek(
                request
                    .customer
                    .as_ref()
                    .and_then(|c| c.date_of_birth.as_ref()),
            ),
        }
    }};
}

/// The same payment through the three requests that a first or a repeat payment can use.
fn sent_by_every_request(
    prepare: fn(PaymentsAuthorizeData) -> PaymentsAuthorizeData,
    customer_date_of_birth: Option<time::Date>,
) -> [Sent; 3] {
    let payment = |data, mandate| RouterData::<Authorize, _, PaymentsResponseData> {
        customer_date_of_birth: customer_date_of_birth.map(Secret::new),
        ..router_data(prepare(authorize_data(data, mandate)))
    };
    let first = payment(card(), None);
    let (data, mandate) = saved_card();
    let repeat = payment(data, mandate);
    [
        sent!(
            payments_grpc::PaymentServiceAuthorizeRequest::foreign_try_from((
                &first,
                common_enums::CallConnectorAction::Trigger,
            ))
            .unwrap()
        ),
        sent!(payments_grpc::PaymentServiceAuthorizeRequest::foreign_try_from(&first).unwrap()),
        sent!(
            payments_grpc::RecurringPaymentServiceChargeRequest::foreign_try_from(&repeat).unwrap()
        ),
    ]
}

#[test]
fn first_and_repeat_payments_carry_the_aft_data() {
    let requests = sent_by_every_request(account_funded, Some(time::macros::date!(1990 - 06 - 15)));
    for sent in requests {
        assert_eq!(
            sent,
            Sent {
                flag: Some(true),
                sender_first_name: Some("Jane".to_string()),
                sender_date_of_birth: None,
                recipient_email: Some("jane@example.com".to_string()),
                recipient_date_of_birth: Some("1990-06-15".to_string()),
                category: Some(DigitalAssetCategory::BlockchainNative.into()),
                // The connector falls back to this one, as the sender has none.
                customer_date_of_birth: Some("1990-06-15".to_string()),
            }
        );
    }
}

#[test]
fn ordinary_payments_carry_no_aft_data() {
    for sent in sent_by_every_request(std::convert::identity, None) {
        assert_eq!(
            sent,
            Sent {
                flag: None,
                sender_first_name: None,
                sender_date_of_birth: None,
                recipient_email: None,
                recipient_date_of_birth: None,
                category: None,
                customer_date_of_birth: None,
            }
        );
    }
}

#[test]
fn recipient_email_and_date_of_birth_are_sent_only_when_present() {
    let email = json!({"email": "jane@example.com"});
    let date_of_birth = json!({"date_of_birth": "1990-06-15"});
    for (details, expected_email, expected_date_of_birth) in [
        (email, Some("jane@example.com"), None),
        (date_of_birth, None, Some("1990-06-15")),
        (json!({"phone_number": "+447700900456"}), None, None),
    ] {
        let sent = payments_grpc::RecipientDetails::foreign_try_from(&recipient(details)).unwrap();

        assert_eq!(exposed(sent.email.as_ref()), expected_email);
        assert_eq!(exposed(sent.date_of_birth.as_ref()), expected_date_of_birth);
    }
}

#[test]
fn digital_asset_category_is_sent_only_when_present() {
    for (category, expected) in [
        (
            StripeDigitalAssetCategory::Stablecoin,
            DigitalAssetCategory::Stablecoin,
        ),
        (
            StripeDigitalAssetCategory::BlockchainNative,
            DigitalAssetCategory::BlockchainNative,
        ),
        (StripeDigitalAssetCategory::Nft, DigitalAssetCategory::Nft),
        (
            StripeDigitalAssetCategory::OtherNonFiat,
            DigitalAssetCategory::OtherNonFiat,
        ),
    ] {
        let metadata = connector_metadata(json!({"stripe": {"digital_asset_category": category}}));
        let sent = payments_grpc::AdditionalConnectorDetails::foreign_from(&metadata);

        assert_eq!(sent.digital_asset_category, Some(expected.into()));
    }

    for metadata in [
        json!({"stripe": {"error_on_requires_action": true}}),
        json!({"checkout": {"purpose_of_payment": "investment"}}),
    ] {
        let sent =
            payments_grpc::AdditionalConnectorDetails::foreign_from(&connector_metadata(metadata));

        assert_eq!(sent.digital_asset_category, None);
    }
}

#[test]
fn sync_carries_the_aft_flag() {
    for flag in [Some(true), Some(false), None] {
        let sync = router_data::<PSync, _>(PaymentsSyncData {
            connector_transaction_id: ResponseId::ConnectorTransactionId("pi_123".to_string()),
            is_account_funded_transaction: flag,
            ..Default::default()
        });
        let sent = payments_grpc::PaymentServiceGetRequest::foreign_try_from(&sync).unwrap();

        assert_eq!(sent.is_account_funding_transaction, flag);
    }
}

#[test]
fn google_pay_says_whether_the_cardholder_was_authenticated() {
    let decrypted = GPayPredecryptData {
        auth_method: None,
        card_exp_month: secret("12"),
        card_exp_year: secret("2030"),
        application_primary_account_number: cards::CardNumber::from_str("4000000000000150")
            .unwrap(),
        cryptogram: Some(secret("cryptogram")),
        eci_indicator: None,
    };
    for authenticated in [Some(true), Some(false), None] {
        let google_pay = PaymentMethodData::Wallet(WalletData::GooglePay(GooglePayWalletData {
            pm_type: "CARD".to_string(),
            description: "Visa 0150".to_string(),
            info: GooglePayPaymentMethodInfo {
                card_network: "VISA".to_string(),
                card_details: "0150".to_string(),
                assurance_details: authenticated.map(|card_holder_authenticated| {
                    GooglePayAssuranceDetails {
                        card_holder_authenticated,
                        account_verified: true,
                    }
                }),
                card_funding_source: None,
            },
            tokenization_data: GpayTokenizationData::Decrypted(decrypted.clone()),
        }));
        let sent = build_unified_connector_service_payment_method(
            google_pay,
            Some(PaymentMethodType::GooglePay),
            Some(&PaymentMethodToken::GooglePayDecrypt(Box::new(
                decrypted.clone(),
            ))),
            None,
        )
        .unwrap();
        let Some(payment_method::PaymentMethod::GooglePaySdk(wallet)) = sent.payment_method else {
            panic!("a decrypted Google Pay payment is sent as a Google Pay wallet");
        };

        assert_eq!(
            wallet.info.and_then(|info| info.assurance_details),
            authenticated.map(|card_holder_authenticated| AssuranceDetails {
                card_holder_authenticated,
                account_verified: true,
            })
        );
    }
}
