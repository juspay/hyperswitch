//! Connector-specific configuration transformer for UCS
//!
//! This module provides functionality to transform connector authentication data
//! into connector-specific configuration structures expected by the Unified Connector Service (UCS).

use std::collections::HashMap;

use common_enums::{connector_enums::Connector, enums::Currency};
use common_utils::{ext_traits::ValueExt, id_type};
use error_stack::ResultExt;
use hyperswitch_domain_models::router_data::ConnectorAuthType;
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use serde::Serialize;

use crate::{
    core::errors::{self, RouterResult},
    types::transformers::ForeignTryFrom,
};

/// Identifiers for the merchant connector account selected for a connector call.
#[derive(Debug, Clone)]
pub struct ConnectorAccountIdentifiers {
    pub merchant_id: id_type::MerchantId,
    pub profile_id: id_type::ProfileId,
    pub merchant_connector_id: id_type::MerchantConnectorAccountId,
}

/// Connector-specific configuration wrapper for UCS.
/// Serializes as: `{"config": {"ConnectorName": {...}}}`
#[derive(Debug, Serialize)]
pub struct UcsConnectorConfig {
    pub config: serde_json::Map<String, serde_json::Value>,
}

impl UcsConnectorConfig {
    /// Creates a new UCS connector config with the connector name as the key in PascalCase
    pub fn new<T: Serialize>(connector: Connector, inner: T) -> RouterResult<Self> {
        let connector_name = format!("{:?}", connector); // PascalCase: Braintree, Cybersource
        let inner_json = serde_json::to_value(&inner)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to serialize connector config inner value")?;
        let mut config = serde_json::Map::new();
        config.insert(connector_name, inner_json);
        Ok(Self { config })
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct WorldpayraftMetadata {
    stp_bank_id: Secret<String>,
    stp_terminal_id: Secret<String>,
}

/// Metadata structures for parsing connector metadata
#[derive(Debug, serde::Deserialize)]
pub struct CybersourceMetadata {
    disable_avs: Option<bool>,
    disable_cvn: Option<bool>,
}

#[derive(Debug, serde::Deserialize)]
pub struct BraintreeMetadata {
    merchant_account_id: Secret<String>,
    merchant_config_currency: String,
    #[serde(default)]
    apple_pay_supported_networks: Vec<String>,
    #[serde(default)]
    apple_pay_merchant_capabilities: Vec<String>,
    #[serde(default)]
    gpay_allowed_auth_methods: Vec<String>,
    #[serde(default)]
    gpay_allowed_card_networks: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct AdyenMetadata {
    endpoint_prefix: Option<Secret<String>>,
}

/// Checkout payment and payout configuration stored on the merchant connector account.
#[derive(Debug, serde::Deserialize)]
pub struct CheckoutMetadata {
    /// Optional Checkout client ID used to derive the account-specific API subdomain.
    connector_client_id: Option<Secret<String>>,
    /// Checkout currency account (`ca_...`) used as the payout `source.id`.
    connector_currency_account_id: Option<Secret<String>>,
}

#[derive(Debug, serde::Deserialize)]
pub struct JpmorganMetadata {
    company_name: Secret<String>,
    product_name: Secret<String>,
    merchant_id: HashMap<Currency, Secret<String>>,
}

#[derive(Debug, serde::Deserialize)]
pub struct WorldpayvantivMetadata {
    merchant_id: Option<HashMap<Currency, Secret<String>>>,
}

#[derive(Debug, serde::Deserialize)]
pub struct SantanderPayoutMetadata {
    client_id: Secret<String>,
    client_secret: Secret<String>,
    workspace_id: Secret<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
enum SantanderPayoutMetadataCompat {
    Flat(SantanderPayoutMetadata),
    Nested { pix_payout: SantanderPayoutMetadata },
}

impl SantanderPayoutMetadataCompat {
    fn into_inner(self) -> SantanderPayoutMetadata {
        match self {
            Self::Flat(m) => m,
            Self::Nested { pix_payout } => pix_payout,
        }
    }
}

/// Optional nSure.ai settings that are not credentials, so they live on the
/// merchant connector account metadata rather than the auth type.
#[derive(Debug, serde::Deserialize)]
pub struct NsureMetadata {
    api_version: Option<String>,
}

/// JP Morgan Orbital merchant provisioning facts. Neither value is a secret: they
/// travel in the request body, not in a header. `bin` selects the back-end
/// authorization host ("000001" = Stratus/US, "000002" = Tandem/Canada) and
/// `terminal_id` is the 3-digit merchant terminal. They cannot be derived by the
/// connector, so they are read from the merchant connector account metadata and
/// forwarded verbatim. If they are absent, UCS rejects the payment with an
/// actionable error rather than guessing - guessing would silently route a Tandem
/// (Canadian) merchant at the Stratus host.
#[derive(Debug, serde::Deserialize)]
pub struct JpmorganOrbitalMetadata {
    bin: Option<String>,
    terminal_id: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct MifinityMetadata {
    brand_id: Option<Secret<String>>,
    destination_account_number: Option<Secret<String>>,
}

#[derive(Debug, serde::Deserialize)]
pub struct TruelayerMetadata {
    merchant_account_id: Option<Secret<String>>,
    account_holder_name: Option<Secret<String>>,
    private_key: Option<Secret<String>>,
    kid: Option<Secret<String>>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct PaysafeMetadata {
    pub account_id: PaysafePaymentMethodDetails,
}

#[derive(Debug, serde::Deserialize)]
pub struct CalidaMetadata {
    shop_name: Secret<String>,
}

/// Cardinal 3DS JWT credentials from the Worldpayxml merchant connector account metadata.
#[derive(Debug, serde::Deserialize)]
pub struct WorldpayxmlMetadata {
    issuer_id: Option<Secret<String>>,
    organizational_unit_id: Option<Secret<String>>,
    jwt_mac_key: Option<Secret<String>>,
}

/// Paysafe payment method details for account_id configuration.
/// Contains per-currency account IDs for card, ACH, Apple Pay, Interac,
/// Skrill, paysafecard and Neteller.
/// This struct is compatible with the UCS Paysafe connector expectations
/// (proto `PaysafePaymentMethodDetails` in the UCS `PaysafeConfig`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaysafePaymentMethodDetails {
    // UCS proto map fields — must always be present in serialized JSON (not Option)
    /// Card account IDs by currency
    #[serde(default)]
    pub card: HashMap<Currency, PaysafeCardAccountId>,
    /// ACH account IDs by currency
    #[serde(default)]
    pub ach: HashMap<Currency, PaysafeAchAccountId>,
    /// Dedicated Apple Pay processing accounts (encrypt/decrypt) by currency
    #[serde(default)]
    pub apple_pay: HashMap<Currency, PaysafeApplePayAccountId>,
    /// Interac e-Transfer account IDs by currency
    #[serde(default)]
    pub interac: HashMap<Currency, PaysafeRedirectAccountId>,
    /// Skrill wallet account IDs by currency
    #[serde(default)]
    pub skrill: HashMap<Currency, PaysafeRedirectAccountId>,
    /// paysafecard account IDs by currency
    #[serde(default)]
    pub pay_safe_card: HashMap<Currency, PaysafeRedirectAccountId>,
    /// Neteller wallet account IDs by currency
    #[serde(default)]
    pub neteller: HashMap<Currency, PaysafeRedirectAccountId>,
}

/// Paysafe card account ID configuration for a specific currency
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaysafeCardAccountId {
    /// Non-3DS account ID
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_three_ds: Option<Secret<String>>,
    /// 3DS account ID
    #[serde(skip_serializing_if = "Option::is_none")]
    pub three_ds: Option<Secret<String>>,
}

/// Paysafe ACH account ID configuration for a specific currency
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaysafeAchAccountId {
    /// ACH account ID
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<Secret<String>>,
}

/// Paysafe dedicated Apple Pay processing account for a specific currency,
/// split by token flow (encrypted PKPaymentToken vs decrypted token).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaysafeApplePayAccountId {
    /// Account ID for the encrypted-token flow
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encrypt: Option<Secret<String>>,
    /// Account ID for the decrypted-token flow
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decrypt: Option<Secret<String>>,
}

/// Paysafe redirect-APM processing account (Interac, Skrill, paysafecard)
/// for a specific currency. Mirrors the native hyperswitch Paysafe connector's
/// `RedirectAccountId` (metadata key `three_ds`) so the same MCA metadata is
/// portable between the native and UCS paths.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaysafeRedirectAccountId {
    /// Processing account ID (native metadata key: `three_ds`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub three_ds: Option<Secret<String>>,
}

#[derive(Debug, serde::Deserialize)]
pub struct GlobalpayMetadata {
    account_name: Option<Secret<String>>,
}

/// Fiserv terminal, read from the merchant connector account metadata as the native connector does
#[derive(Debug, serde::Deserialize)]
pub struct FiservMetadata {
    terminal_id: Option<Secret<String>>,
}

#[derive(Debug, serde::Deserialize)]
pub struct RapydMetadata {
    country_of_incorporation: Option<common_enums::CountryAlpha2>,
}

impl TryFrom<&Option<common_utils::pii::SecretSerdeValue>> for RapydMetadata {
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        meta_data: &Option<common_utils::pii::SecretSerdeValue>,
    ) -> Result<Self, Self::Error> {
        match meta_data {
            Some(meta_data) => meta_data
                .clone()
                .expose()
                .parse_value::<Self>("RapydMetadata")
                .change_context(errors::ConnectorError::InvalidConnectorConfig {
                    config: "country_of_incorporation",
                }),
            None => Ok(Self {
                country_of_incorporation: None,
            }),
        }
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct PeachpaymentsMetadata {
    client_merchant_reference_id: Secret<String>,
    merchant_payment_method_route_id: Secret<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct TsysTransitMetadata {
    merchant_street_address: Option<Secret<String>>,
    customer_service_phone_number: Option<Secret<String>>,
    merchant_url: Option<url::Url>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct JuspayMetadata {
    pub merchant_id: String,
    pub base_url: String,
    pub juspay_encryption_public_key: Secret<String>,
    pub response_decryption_private_key: Secret<String>,
    pub card_sync_key_id: String,
}

/// `RapidconnectConfig.payment_channel` oneof. Only ecommerce is implemented in Prism (no MOTO).
#[derive(Debug, Clone, serde::Serialize)]
pub enum RapidconnectPaymentChannel {
    /// Ecommerce channel: Merchant ID (MerchID), Datawire ID (DID) and merchant website (EcommURL)
    Ecommerce {
        merchant_id: Secret<String>,
        datawire_id: Secret<String>,
        merchant_website_url: String,
    },
}

/// Netcetera authentication-connector metadata, keyed as the Netcetera MCA form stores it.
#[derive(Debug, serde::Deserialize)]
pub struct NetceteraMetadata {
    pub mcc: Option<common_enums::MerchantCategoryCode>,
    pub merchant_country_code: Option<String>,
    pub merchant_name: Option<String>,
    pub three_ds_requestor_name: Option<String>,
    pub three_ds_requestor_id: Option<String>,
    pub merchant_configuration_id: Option<String>,
}

/// Connector-specific configuration enum for all supported connectors
#[derive(Debug, Clone, serde::Serialize)]
pub enum ConnectorSpecificConfig {
    /// Affirm connector configuration (public/private API key pair, HTTP Basic auth)
    Affirm {
        public_key: Secret<String>,
        private_key: Secret<String>,
    },
    /// Adyen connector configuration
    Adyen {
        api_key: Secret<String>,
        merchant_account: Secret<String>,
        review_key: Option<Secret<String>>,
        endpoint_prefix: Option<Secret<String>>,
    },
    /// Braintree connector configuration
    Braintree {
        public_key: Secret<String>,
        private_key: Secret<String>,
        merchant_account_id: Secret<String>,
        merchant_config_currency: Option<String>,
        apple_pay_supported_networks: Vec<String>,
        apple_pay_merchant_capabilities: Vec<String>,
        gpay_allowed_auth_methods: Vec<String>,
        gpay_allowed_card_networks: Vec<String>,
    },
    /// Cybersource connector configuration
    Cybersource {
        api_key: Secret<String>,
        merchant_account: Secret<String>,
        api_secret: Secret<String>,
        disable_avs: Option<bool>,
        disable_cvn: Option<bool>,
    },
    /// Stripe connector configuration
    Stripe { api_key: Secret<String> },
    /// PayPal connector configuration
    Paypal {
        client_id: Secret<String>,
        client_secret: Secret<String>,
        payer_id: Option<Secret<String>>,
    },
    /// Truelayer connector configuration
    Truelayer {
        client_id: Secret<String>,
        client_secret: Secret<String>,
        merchant_account_id: Option<Secret<String>>,
        account_holder_name: Option<Secret<String>>,
        private_key: Option<Secret<String>>,
        kid: Option<Secret<String>>,
    },
    /// Revolv3 connector configuration
    Revolv3 { api_key: Secret<String> },
    /// Payconex connector configuration
    Payconex {
        api_key: Secret<String>,
        account_id: Secret<String>,
        base_url: Option<String>,
    },
    /// Citigate connector configuration
    Citigate {
        api_key: Secret<String>,
        key1: Secret<String>,
        base_url: Option<String>,
    },
    /// Eron connector configuration
    Eron {
        api_key: Secret<String>,
        key1: Secret<String>,
        api_secret: Secret<String>,
        base_url: Option<String>,
    },
    /// Worldpay Native RAFT connector configuration
    Worldpayraft {
        license: Secret<String>,
        merchant_id: Secret<String>,
        base_url: Option<String>,
        stp_bank_id: Secret<String>,
        stp_terminal_id: Secret<String>,
    },
    /// PayNearMe connector configuration
    Paynearme {
        /// PayNearMe API Secret Key. Used only to compute the HMAC-SHA256
        /// request signature; it is never transmitted to PayNearMe.
        api_key: Secret<String>,
        /// PayNearMe Site Identifier.
        key1: Secret<String>,
        base_url: Option<String>,
    },
    /// Fiservcommercehub connector configuration
    Fiservcommercehub {
        api_key: Secret<String>,
        secret: Secret<String>,
        merchant_id: Secret<String>,
        terminal_id: Secret<String>,
    },
    /// Checkout connector configuration
    Checkout {
        api_key: Secret<String>,
        api_secret: Secret<String>,
        processing_channel_id: Secret<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        connector_client_id: Option<Secret<String>>,
        /// Payout-only Checkout currency account (`ca_...`) used as `source.id`.
        #[serde(skip_serializing_if = "Option::is_none")]
        connector_currency_account_id: Option<Secret<String>>,
    },
    /// Authorize.net connector configuration
    Authorizedotnet {
        name: Secret<String>,
        transaction_key: Secret<String>,
    },
    /// Bank of America connector configuration
    Bankofamerica {
        api_key: Secret<String>,
        merchant_account: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Bluesnap connector configuration
    Bluesnap {
        username: Secret<String>,
        password: Secret<String>,
    },
    /// Worldpay connector configuration
    Worldpay {
        username: Secret<String>,
        password: Secret<String>,
        entity_id: Secret<String>,
        merchant_name: Option<Secret<String>>,
    },
    /// Paysafe connector configuration
    Paysafe {
        username: Secret<String>,
        password: Secret<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        account_id: Option<PaysafePaymentMethodDetails>,
    },
    /// Trustpay connector configuration
    Trustpay {
        api_key: Secret<String>,
        project_id: Secret<String>,
        secret_key: Secret<String>,
    },
    /// Nexinets connector configuration
    Nexinets {
        merchant_id: Secret<String>,
        api_key: Secret<String>,
    },
    /// Bambora connector configuration
    Bambora {
        merchant_id: Secret<String>,
        api_key: Secret<String>,
    },
    /// Cashfree connector configuration
    Cashfree {
        app_id: Secret<String>,
        secret_key: Secret<String>,
    },
    /// Razorpay connector configuration
    Razorpay {
        api_key: Secret<String>,
        api_secret: Option<Secret<String>>,
    },
    /// Shift4 connector configuration
    Shift4 { api_key: Secret<String> },
    /// Globalpay connector configuration
    Globalpay {
        app_id: Secret<String>,
        app_key: Secret<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        account_name: Option<Secret<String>>,
    },
    /// Fiserv connector configuration
    Fiserv {
        api_key: Secret<String>,
        merchant_account: Secret<String>,
        api_secret: Secret<String>,
        terminal_id: Option<Secret<String>>,
    },
    /// Fiservemea connector configuration
    Fiservemea {
        api_key: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Noon connector configuration
    Noon {
        api_key: Secret<String>,
        business_identifier: Secret<String>,
        application_identifier: Secret<String>,
    },
    /// Dlocal connector configuration
    Dlocal {
        x_login: Secret<String>,
        x_trans_key: Secret<String>,
        secret: Secret<String>,
    },
    /// Nuvei connector configuration
    Moneris {
        client_secret: Secret<String>,
        client_id: Secret<String>,
        merchant_id: Secret<String>,
    },
    /// Etisalat Payment Gateway (EPG). All requests carry auth in the JSON body:
    /// `user_name`, `password`, and `customer` (merchant identifier).
    Etisalat {
        user_name: Secret<String>,
        password: Secret<String>,
        customer: Secret<String>,
    },
    /// Merchante (MerchantE by Omise) — credentials are sent inside the
    /// urlencoded request body (`profile_id` + `profile_key`), not headers.
    /// Field order and names must mirror hyperswitch-prism's
    /// `ConnectorSpecificConfig::Merchante` variant.
    Merchante {
        profile_id: Secret<String>,
        profile_key: Secret<String>,
    },
    /// Nuvei connector configuration
    Nuvei {
        merchant_id: Secret<String>,
        merchant_site_id: Secret<String>,
        merchant_secret: Secret<String>,
    },
    /// Mollie connector configuration
    Mollie {
        api_key: Secret<String>,
        profile_token: Option<Secret<String>>,
    },
    /// Multisafepay connector configuration
    Multisafepay { api_key: Secret<String> },
    /// Rapyd connector configuration
    Rapyd {
        access_key: Secret<String>,
        secret_key: Secret<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        country_of_incorporation: Option<i32>,
    },
    /// Payu connector configuration
    Payu {
        api_key: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Cryptopay connector configuration
    Cryptopay {
        api_key: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Iatapay connector configuration
    Iatapay {
        client_id: Secret<String>,
        merchant_id: Secret<String>,
        client_secret: Secret<String>,
    },
    /// Cashtocode connector configuration
    Cashtocode {
        auth_key_map: HashMap<Currency, common_utils::pii::SecretSerdeValue>,
    },
    /// Payload connector configuration
    Payload {
        auth_key_map: HashMap<Currency, common_utils::pii::SecretSerdeValue>,
    },
    /// Xendit connector configuration
    Xendit { api_key: Secret<String> },
    /// Helcim connector configuration
    Helcim { api_key: Secret<String> },
    /// Airwallex connector configuration
    Airwallex {
        api_key: Secret<String>,
        client_id: Secret<String>,
    },
    /// Forte connector configuration
    Forte {
        api_access_id: Secret<String>,
        organization_id: Secret<String>,
        location_id: Secret<String>,
        api_secret_key: Secret<String>,
    },
    /// Global Payments RealEx (legacy Global Payments XML API) configuration.
    /// Field names mirror `GlobalpaymentsRealexConfig` in the connector-service proto.
    /// `shared_secret`   = shared secret used to build the sha1 digest (never sent verbatim)
    /// `merchant_id`     = Merchant Id / Client Id (`<merchantid>`)
    /// `account`         = RealEx sub-account, e.g. "internet" (`<account>`)
    /// `refund_password` = rebate/refund password, hashed into `<refundhash>`
    GlobalpaymentsRealex {
        shared_secret: Secret<String>,
        merchant_id: Secret<String>,
        account: Secret<String>,
        refund_password: Secret<String>,
    },
    /// Paytm connector configuration
    Paytm {
        merchant_id: Secret<String>,
        merchant_key: Secret<String>,
        website: Secret<String>,
        client_id: Option<Secret<String>>,
    },
    /// Payme connector configuration
    Payme {
        seller_payme_id: Secret<String>,
        payme_client_key: Option<Secret<String>>,
    },
    /// Nmi connector configuration
    Nmi {
        api_key: Secret<String>,
        public_key: Option<Secret<String>>,
    },
    /// Volt connector configuration
    Volt {
        username: Secret<String>,
        password: Secret<String>,
        client_id: Secret<String>,
        client_secret: Secret<String>,
    },
    /// Phonepe connector configuration
    Phonepe {
        merchant_id: Secret<String>,
        salt_key: Secret<String>,
        salt_index: Secret<String>,
    },
    /// Elavon connector configuration
    Elavon {
        ssl_merchant_id: Secret<String>,
        ssl_user_id: Secret<String>,
        ssl_pin: Secret<String>,
        ssl_vendor_id: Option<Secret<String>>,
    },
    /// Elavon Payment Gateway (EPG) - Elavon's JSON REST gateway, HTTP Basic auth.
    /// NOT the `Elavon` variant above, which is Elavon Converge (an XML API).
    /// Field names must match `ConnectorSpecificConfig::ElavonPg` in the
    /// connector-service repo (`crates/types-traits/domain_types/src/router_data.rs`).
    /// `api_key` = merchant alias, the HTTP Basic username
    /// `key1`    = secret API key (`sk_...`), the HTTP Basic password
    ElavonPg {
        api_key: Secret<String>,
        key1: Secret<String>,
        base_url: Option<String>,
    },
    /// Redsys connector configuration
    Redsys {
        merchant_id: Secret<String>,
        terminal_id: Secret<String>,
        sha256_pwd: Secret<String>,
    },
    /// Trustpayments connector configuration
    Trustpayments {
        username: Secret<String>,
        password: Secret<String>,
        site_reference: Secret<String>,
    },
    /// Novalnet connector configuration
    Novalnet {
        product_activation_key: Secret<String>,
        payment_access_key: Secret<String>,
        tariff_id: Secret<String>,
    },
    /// nSure.ai connector configuration.
    ///
    /// `api_key` is the authorization key, sent verbatim in the `Authorization`
    /// header with no `Bearer`/`Basic` prefix. `app_id` is the Application ID
    /// from the same nSure.ai portal screen. `api_version` reaches the provider
    /// as `x-nsure-api-version`; the connector-service defaults it to 2.0.0 when
    /// unset.
    Nsure {
        api_key: Secret<String>,
        /// Optional on the connector-service side; a header-key-only account
        /// authenticates with `api_key` alone.
        app_id: Option<Secret<String>>,
        api_version: Option<String>,
    },
    /// Gigadat connector configuration
    Gigadat {
        security_token: Secret<String>,
        access_token: Secret<String>,
        campaign_id: Secret<String>,
    },
    /// Zift connector configuration
    Zift {
        user_name: Secret<String>,
        password: Secret<String>,
        account_id: Secret<String>,
    },
    /// Getnet connector configuration
    Getnet {
        api_key: Secret<String>,
        api_secret: Secret<String>,
        seller_id: Secret<String>,
    },
    /// Hyperpg connector configuration
    Hyperpg {
        username: Secret<String>,
        password: Secret<String>,
        merchant_id: Secret<String>,
    },
    /// Fiuu connector configuration
    Fiuu {
        merchant_id: Secret<String>,
        verify_key: Secret<String>,
        secret_key: Secret<String>,
    },
    /// Tsys connector configuration
    Tsys {
        device_id: Secret<String>,
        transaction_key: Secret<String>,
        developer_id: Secret<String>,
    },
    /// TsysTransit (TransIT XML, API3.0) connector configuration. Same auth shape as
    /// the legacy JSON Tsys but a separate variant so the UCS side can route
    /// to the tsys_transit ConnectorIntegration impls.
    TsysTransit {
        device_id: Secret<String>,
        transaction_key: Secret<String>,
        developer_id: Secret<String>,
        merchant_street_address: Option<Secret<String>>,
        customer_service_phone_number: Option<Secret<String>>,
        merchant_url: Option<String>,
    },
    /// Rapid Connect (Fiserv UMF over Datawire) connector configuration. Uses the ecommerce
    /// channel's MID / DID; the merchant-detail overrides are omitted when unset.
    Rapidconnect {
        group_id: Secret<String>,
        terminal_id: Secret<String>,
        tpp_id: Secret<String>,
        payment_channel: RapidconnectPaymentChannel,
        #[serde(skip_serializing_if = "Option::is_none")]
        customer_service_phone_number: Option<Secret<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_category_code: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_street_address: Option<Secret<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_city: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_state: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_postal_code: Option<String>,
    },
    /// Bamboraapac connector configuration
    Bamboraapac {
        username: Secret<String>,
        password: Secret<String>,
        account_number: Secret<String>,
    },
    /// Worldpayxml connector configuration
    Worldpayxml {
        api_username: Secret<String>,
        api_password: Secret<String>,
        merchant_code: Secret<String>,
        issuer_id: Option<Secret<String>>,
        organizational_unit_id: Option<Secret<String>>,
        jwt_mac_key: Option<Secret<String>>,
    },
    /// Datatrans connector configuration
    Datatrans {
        merchant_id: Secret<String>,
        password: Secret<String>,
    },
    /// Placetopay connector configuration
    Placetopay {
        login: Secret<String>,
        tran_key: Secret<String>,
    },
    /// Loonio connector configuration
    Loonio {
        merchant_id: Secret<String>,
        merchant_token: Secret<String>,
    },
    /// Powertranz connector configuration
    Powertranz {
        power_tranz_id: Secret<String>,
        power_tranz_password: Secret<String>,
    },
    /// Hipay connector configuration
    Hipay {
        api_key: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Jpmorgan connector configuration
    Jpmorgan {
        client_id: Secret<String>,
        thumbprint: Secret<String>,
        private_key: Secret<String>,
        resource_id: Secret<String>,
        merchant_id: Option<HashMap<Currency, Secret<String>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        company_name: Option<Secret<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        product_name: Option<Secret<String>>,
    },
    /// Peachpayments connector configuration
    Peachpayments {
        api_key: Secret<String>,
        tenant_id: Secret<String>,
        client_merchant_reference_id: Option<Secret<String>>,
        merchant_payment_method_route_id: Option<Secret<String>>,
    },
    /// Billwerk connector configuration
    Billwerk {
        api_key: Secret<String>,
        public_api_key: Secret<String>,
    },
    /// Authipay connector configuration
    Authipay {
        api_key: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Nexixpay connector configuration
    Nexixpay { api_key: Secret<String> },
    /// Calida connector configuration
    Calida {
        api_key: Secret<String>,
        shop_name: Option<Secret<String>>,
    },
    /// Celero connector configuration
    Celero { api_key: Secret<String> },
    /// Stax connector configuration
    Stax { api_key: Secret<String> },
    /// Silverflow connector configuration
    Silverflow {
        api_key: Secret<String>,
        api_secret: Secret<String>,
        merchant_acceptor_key: Secret<String>,
    },
    /// Wellsfargo connector configuration
    Wellsfargo {
        api_key: Secret<String>,
        merchant_account: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Paybox connector configuration
    Paybox {
        site: Secret<String>,
        rank: Secret<String>,
        key: Secret<String>,
        merchant_id: Secret<String>,
    },
    /// Payhound connector configuration
    Payhound {
        api_key: Secret<String>,
        api_secret: Secret<String>,
    },
    /// iPay (Banca Transilvania) connector configuration
    Ipay {
        username: Secret<String>,
        password: Secret<String>,
    },
    /// Barclaycard connector configuration
    Barclaycard {
        api_key: Secret<String>,
        merchant_account: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Tesouro connector configuration
    Tesouro {
        api_key: Secret<String>,
        key1: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Ilixium connector configuration
    /// `api_key`    = Digest Calculation Password (input to `x-merchant-digest`)
    /// `key1`       = MerchantId (request body `merchant.merchantId`)
    /// `api_secret` = AccountId  (request body `merchant.accountId`)
    Ilixium {
        api_key: Secret<String>,
        key1: Secret<String>,
        api_secret: Secret<String>,
    },
    /// Ecommpay connector configuration (Gate API v2).
    /// Field names must match `EcommpayConfig` in the connector-service repo.
    /// `project_id` = `general.project_id` (from `key1`)
    /// `secret_key` = HMAC-SHA512 signing key (from `api_key`); never transmitted
    Ecommpay {
        project_id: Secret<String>,
        secret_key: Secret<String>,
    },
    /// JP Morgan Orbital (Chase Paymentech Orbital Gateway JSON API v4).
    /// NOT the `Jpmorgan` variant, which is the OAuth2-based Payments API v2.
    /// Field names must match `ConnectorSpecificConfig::JpmorganOrbital` in the
    /// connector-service repo (`crates/types-traits/domain_types/src/router_data.rs`).
    /// `username`    = `orbitalConnectionUsername` header (from `api_key`)
    /// `password`    = `orbitalConnectionPassword` header (from `api_secret`)
    /// `merchant_id` = `merchantID` header, also echoed as body `merchant.merchantID` (from `key1`)
    /// `bin` / `terminal_id` are non-secret provisioning values read from MCA metadata.
    JpmorganOrbital {
        username: Secret<String>,
        password: Secret<String>,
        merchant_id: Secret<String>,
        bin: Option<String>,
        terminal_id: Option<String>,
    },
    /// Finix connector configuration
    Finix {
        finix_user_name: Secret<String>,
        finix_password: Secret<String>,
        merchant_identity_id: Secret<String>,
        merchant_id: Secret<String>,
    },
    /// Worldpayvantiv connector configuration
    Worldpayvantiv {
        user: Secret<String>,
        password: Secret<String>,
        /// Merchant ID from the connector credentials, for `SignatureKey` / `MultiAuthKey` auth
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_id: Option<Secret<String>>,
        /// Merchant IDs keyed by currency from the connector metadata, for `BodyKey` auth
        #[serde(skip_serializing_if = "Option::is_none")]
        merchant_id_by_currency: Option<HashMap<Currency, Secret<String>>>,
    },
    /// Trustly connector configuration
    Trustly {
        username: Secret<String>,
        password: Secret<String>,
        private_key: Secret<String>,
    },
    /// Itaubank connector configuration
    Itaubank {
        client_id: Secret<String>,
        client_secret: Secret<String>,
        certificates: Option<Secret<String>>,
        private_key: Option<Secret<String>>,
    },
    /// Deutsche Bank CSEAL configuration
    Deutschebank {
        customer_identifier: Secret<String>,
        key_id: Secret<String>,
        signing_private_key: Secret<String>,
        client_certificate_bundle: Secret<String>,
    },
    /// Imerchantsolutions connector configuration
    Imerchantsolutions {
        api_key: Secret<String>,
        merchant_id: Option<Secret<String>>,
    },
    /// AbsaSanlam connector configuration
    AbsaSanlam {
        api_key: Secret<String>,
        merchant_id: String,
    },
    /// GotymeSanlam connector configuration
    GotymeSanlam {
        api_key: Secret<String>,
        merchant_id: String,
        profile_id: String,
        connector_id: String,
    },
    /// InterPayments surcharge connector configuration
    Interpayments {
        api_key: Secret<String>,
        base_url: Option<String>,
    },
    /// Givepayments connector configuration
    Givepayments { api_key: Secret<String> },
    /// Juspay Account Updater configuration
    Juspay {
        api_key: Secret<String>,
        merchant_id: String,
        base_url: String,
        juspay_encryption_public_key: Secret<String>,
        response_decryption_private_key: Secret<String>,
        card_sync_key_id: String,
    },
    /// Netcetera 3DS Server configuration. The mTLS certificate pair is optional because an
    /// external vault may terminate TLS on the outbound route instead.
    Netcetera {
        certificate: Option<Secret<String>>,
        private_key: Option<Secret<String>>,
        merchant_configuration_id: Option<String>,
        three_ds_requestor_id: Option<String>,
        three_ds_requestor_name: Option<String>,
        // UCS's `NetceteraConfig` proto message requires this field even when unset; omitting
        // it here fails deserialization on the UCS side and silently falls back to legacy
        // headers, dropping merchant_configuration_id/three_ds_requestor_id/name too.
        base_url: Option<url::Url>,
    },
    /// Santander payout connector configuration
    Santander {
        certificates: Secret<String>,
        private_key: Secret<String>,
        client_id: Secret<String>,
        client_secret: Secret<String>,
        workspace_id: Secret<String>,
    },
    /// Mifinity connector configuration
    Mifinity {
        key: Secret<String>,
        brand_id: Option<Secret<String>>,
        destination_account_number: Option<Secret<String>>,
    },
    /// Saferpay (SIX Payment Services) connector configuration
    Saferpay {
        /// API username (HTTP Basic username)
        api_key: Secret<String>,
        /// API password (HTTP Basic password)
        key1: Secret<String>,
        /// CustomerId (RequestHeader.CustomerId)
        api_secret: Secret<String>,
        /// TerminalId (request body TerminalId)
        key2: Secret<String>,
    },
    /// Global Payments Heartland (Portico gateway) connector configuration
    GlobalpaymentsHeartland {
        /// Portico SecretAPIKey (skapi_cert_... / skapi_prod_...), sent in the SOAP
        /// body at Ver1.0/Header/SecretAPIKey
        api_key: Secret<String>,
    },
    /// Pay.com connector configuration
    /// `api_key` = the `x-paycom-api-key` value (`test_…` sandbox, `live_…` production)
    Paydotcom { api_key: Secret<String> },
    /// Better Payment connector configuration
    Betterpayment {
        /// API key (HTTP Basic Auth username)
        api_key: Secret<String>,
        /// API password (HTTP Basic Auth password)
        api_password: Secret<String>,
        /// Incoming key used for webhook HMAC-SHA256 signature verification
        #[serde(skip_serializing_if = "Option::is_none")]
        webhook_key: Option<Secret<String>>,
    },
}

impl
    ForeignTryFrom<(
        Connector,
        &ConnectorAuthType,
        Option<&serde_json::Value>,
        Option<&ConnectorAccountIdentifiers>,
    )> for ConnectorSpecificConfig
{
    type Error = error_stack::Report<errors::ApiErrorResponse>;

    fn foreign_try_from(
        (connector, auth, metadata, connector_account_identifiers): (
            Connector,
            &ConnectorAuthType,
            Option<&serde_json::Value>,
            Option<&ConnectorAccountIdentifiers>,
        ),
    ) -> Result<Self, Self::Error> {
        let err = |msg: &str| {
            error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(msg.to_string())
        };

        match connector {
            Connector::Adyen => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let adyen_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<AdyenMetadata>(m.clone())
                                .map_err(|_| err("Invalid Adyen metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Adyen {
                        api_key: api_key.clone(),
                        merchant_account: key1.clone(),
                        review_key: Some(api_secret.clone()),
                        endpoint_prefix: adyen_meta
                            .as_ref()
                            .and_then(|m| m.endpoint_prefix.clone()),
                    })
                }
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let adyen_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<AdyenMetadata>(m.clone())
                                .map_err(|_| err("Invalid Adyen metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Adyen {
                        api_key: api_key.clone(),
                        merchant_account: key1.clone(),
                        review_key: None,
                        endpoint_prefix: adyen_meta
                            .as_ref()
                            .and_then(|m| m.endpoint_prefix.clone()),
                    })
                }
                _ => Err(err("Adyen requires SignatureKey or BodyKey auth type")),
            },
            Connector::Cybersource => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let cybersource_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<CybersourceMetadata>(m.clone())
                                .map_err(|_| err("Invalid Cybersource metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Cybersource {
                        api_key: api_key.clone(),
                        merchant_account: key1.clone(),
                        api_secret: api_secret.clone(),
                        disable_avs: cybersource_meta.as_ref().and_then(|m| m.disable_avs),
                        disable_cvn: cybersource_meta.as_ref().and_then(|m| m.disable_cvn),
                    })
                }
                _ => Err(err("Cybersource requires SignatureKey auth type")),
            },
            Connector::Braintree => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1: _,
                    api_secret,
                } => {
                    let braintree_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<BraintreeMetadata>(m.clone())
                                .map_err(|_| err("Invalid Braintree metadata format"))
                        })
                        .transpose()?
                        .ok_or_else(|| err("Braintree requires metadata with merchant_account_id and merchant_config_currency"))?;

                    Ok(Self::Braintree {
                        public_key: api_key.clone(),
                        private_key: api_secret.clone(),
                        merchant_account_id: braintree_meta.merchant_account_id,
                        merchant_config_currency: Some(braintree_meta.merchant_config_currency),
                        apple_pay_supported_networks: braintree_meta.apple_pay_supported_networks,
                        apple_pay_merchant_capabilities: braintree_meta
                            .apple_pay_merchant_capabilities,
                        gpay_allowed_auth_methods: braintree_meta.gpay_allowed_auth_methods,
                        gpay_allowed_card_networks: braintree_meta.gpay_allowed_card_networks,
                    })
                }
                _ => Err(err("Braintree requires SignatureKey auth type")),
            },
            Connector::Stripe => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Stripe {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Stripe requires HeaderKey auth type")),
            },
            Connector::Truelayer => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let truelayer_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<TruelayerMetadata>(m.clone())
                                .map_err(|_| err("Invalid Truelayer metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Truelayer {
                        client_id: api_key.clone(),
                        client_secret: key1.clone(),
                        merchant_account_id: truelayer_meta
                            .as_ref()
                            .and_then(|m| m.merchant_account_id.clone()),
                        account_holder_name: truelayer_meta
                            .as_ref()
                            .and_then(|m| m.account_holder_name.clone()),
                        private_key: truelayer_meta.as_ref().and_then(|m| m.private_key.clone()),
                        kid: truelayer_meta.as_ref().and_then(|m| m.kid.clone()),
                    })
                }
                _ => Err(err("Truelayer requires BodyKey auth type")),
            },
            Connector::Paypal => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Paypal {
                    client_id: key1.clone(),
                    client_secret: api_key.clone(),
                    payer_id: None,
                }),
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Paypal {
                    client_id: key1.clone(),
                    client_secret: api_key.clone(),
                    payer_id: Some(api_secret.clone()),
                }),
                _ => Err(err("Paypal requires BodyKey or SignatureKey auth type")),
            },
            Connector::Revolv3 => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Revolv3 {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Revolv3 requires HeaderKey auth type")),
            },
            Connector::Fiservcommercehub => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Fiservcommercehub {
                    api_key: api_key.clone(),
                    secret: api_secret.clone(),
                    merchant_id: key1.clone(),
                    terminal_id: key2.clone(),
                }),
                _ => Err(err("Fiservcommercehub requires MultiAuthKey auth type")),
            },
            Connector::Calida => match auth {
                ConnectorAuthType::HeaderKey { api_key } => {
                    let calida_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<CalidaMetadata>(m.clone())
                                .map_err(|_| err("Invalid Calida metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Calida {
                        api_key: api_key.clone(),
                        shop_name: calida_meta.as_ref().map(|m| m.shop_name.clone()),
                    })
                }
                _ => Err(err("Calida requires HeaderKey auth type")),
            },
            Connector::Celero => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Celero {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Celero requires HeaderKey auth type")),
            },
            Connector::Paydotcom => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Paydotcom {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Paydotcom requires HeaderKey auth type")),
            },
            Connector::Betterpayment => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Betterpayment {
                    api_key: api_key.clone(),
                    api_password: key1.clone(),
                    webhook_key: None,
                }),
                _ => Err(err("Betterpayment requires BodyKey auth type")),
            },
            Connector::Helcim => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Helcim {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Helcim requires HeaderKey auth type")),
            },
            Connector::Multisafepay => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Multisafepay {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Multisafepay requires HeaderKey auth type")),
            },
            Connector::Nexixpay => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Nexixpay {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Nexixpay requires HeaderKey auth type")),
            },
            Connector::Shift4 => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Shift4 {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Shift4 requires HeaderKey auth type")),
            },
            Connector::Stax => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Stax {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Stax requires HeaderKey auth type")),
            },
            Connector::Xendit => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Xendit {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Xendit requires HeaderKey auth type")),
            },
            Connector::Airwallex => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Airwallex {
                    api_key: api_key.clone(),
                    client_id: key1.clone(),
                }),
                _ => Err(err("Airwallex requires BodyKey auth type")),
            },
            Connector::Authorizedotnet => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Authorizedotnet {
                    name: api_key.clone(),
                    transaction_key: key1.clone(),
                }),
                _ => Err(err("Authorizedotnet requires BodyKey auth type")),
            },
            Connector::Bambora => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Bambora {
                    merchant_id: key1.clone(),
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Bambora requires BodyKey auth type")),
            },
            Connector::Billwerk => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Billwerk {
                    api_key: api_key.clone(),
                    public_api_key: key1.clone(),
                }),
                _ => Err(err("Billwerk requires BodyKey auth type")),
            },
            Connector::Bluesnap => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Bluesnap {
                    username: key1.clone(),
                    password: api_key.clone(),
                }),
                _ => Err(err("Bluesnap requires BodyKey auth type")),
            },
            Connector::Cryptopay => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Cryptopay {
                    api_key: api_key.clone(),
                    api_secret: key1.clone(),
                }),
                _ => Err(err("Cryptopay requires BodyKey auth type")),
            },
            Connector::Datatrans => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Datatrans {
                    merchant_id: key1.clone(),
                    password: api_key.clone(),
                }),
                _ => Err(err("Datatrans requires BodyKey auth type")),
            },
            Connector::Globalpay => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let globalpay_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<GlobalpayMetadata>(m.clone())
                                .map_err(|_| err("Invalid Globalpay metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Globalpay {
                        app_id: key1.clone(),
                        app_key: api_key.clone(),
                        account_name: globalpay_meta.and_then(|m| m.account_name),
                    })
                }
                _ => Err(err("Globalpay requires BodyKey auth type")),
            },
            Connector::Hipay => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Hipay {
                    api_key: api_key.clone(),
                    api_secret: key1.clone(),
                }),
                _ => Err(err("Hipay requires BodyKey auth type")),
            },
            Connector::Jpmorgan => {
                let (client_id, thumbprint, private_key, resource_id) = match auth {
                    ConnectorAuthType::MultiAuthKey {
                        api_key,
                        key1,
                        api_secret,
                        key2,
                    } => (
                        api_key.clone(),
                        key1.clone(),
                        api_secret.clone(),
                        key2.clone(),
                    ),
                    _ => return Err(err("Jpmorgan requires MultiAuthKey auth type")),
                };
                let jpm_meta = metadata
                    .map(|m| {
                        m.clone()
                            .parse_value::<JpmorganMetadata>("JpmorganMetadata")
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Invalid Jpmorgan metadata format")
                    })
                    .transpose()?;
                Ok(Self::Jpmorgan {
                    client_id,
                    thumbprint,
                    private_key,
                    resource_id,
                    merchant_id: jpm_meta
                        .as_ref()
                        .map(|m| m.merchant_id.clone()),
                    company_name: jpm_meta.as_ref().map(|m| m.company_name.clone()),
                    product_name: jpm_meta.as_ref().map(|m| m.product_name.clone()),
                })
            }
            Connector::Loonio => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Loonio {
                    merchant_id: api_key.clone(),
                    merchant_token: key1.clone(),
                }),
                _ => Err(err("Loonio requires BodyKey auth type")),
            },
            Connector::Paysafe => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let paysafe_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<PaysafeMetadata>(m.clone())
                                .map_err(|_| err("Invalid Paysafe metadata format"))
                        })
                        .transpose()?;
                    Ok(Self::Paysafe {
                        username: api_key.clone(),
                        password: key1.clone(),
                        account_id: paysafe_meta.map(|m| m.account_id),
                    })
                }
                _ => Err(err("Paysafe requires BodyKey auth type")),
            },
            Connector::Payu => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Payu {
                    api_key: api_key.clone(),
                    api_secret: key1.clone(),
                }),
                _ => Err(err("Payu requires BodyKey auth type")),
            },
            Connector::Placetopay => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Placetopay {
                    login: api_key.clone(),
                    tran_key: key1.clone(),
                }),
                _ => Err(err("Placetopay requires BodyKey auth type")),
            },
            Connector::Powertranz => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Powertranz {
                    power_tranz_id: key1.clone(),
                    power_tranz_password: api_key.clone(),
                }),
                _ => Err(err("Powertranz requires BodyKey auth type")),
            },
            Connector::Rapyd => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let rapyd_meta = metadata
                        .map(|meta| {
                            serde_json::from_value::<RapydMetadata>(meta.clone())
                                .map_err(|_| err("Invalid rapyd metadata format"))
                        })
                        .transpose()?;
                    let country_of_incorporation = rapyd_meta
                        .and_then(|meta| meta.country_of_incorporation)
                        .map(|country| {
                            unified_connector_service_client::payments::CountryAlpha2::from_str_name(
                                &country.to_string(),
                            )
                            .map(i32::from)
                            .ok_or_else(|| err("Invalid rapyd country_of_incorporation"))
                        })
                        .transpose()?;
                    Ok(Self::Rapyd {
                        access_key: api_key.clone(),
                        secret_key: key1.clone(),
                        country_of_incorporation,
                    })
                }
                _ => Err(err("Rapyd requires BodyKey auth type")),
            },
            Connector::Peachpayments => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let peach_meta = metadata
                        .map(|meta| {
                            serde_json::from_value::<PeachpaymentsMetadata>(meta.clone())
                                .map_err(|_| err("Invalid peachpayments metadata format"))
                        })
                        .transpose()?;
                    Ok(Self::Peachpayments {
                        api_key: api_key.clone(),
                        tenant_id: key1.clone(),
                        client_merchant_reference_id: peach_meta
                            .as_ref()
                            .map(|metadata| metadata.client_merchant_reference_id.clone()),
                        merchant_payment_method_route_id: peach_meta
                            .as_ref()
                            .map(|metadata| metadata.merchant_payment_method_route_id.clone()),
                    })
                }
                _ => Err(err("Peachpayments requires BodyKey auth type")),
            },
            Connector::Nexinets => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Nexinets {
                    merchant_id: key1.clone(),
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Nexinets requires BodyKey auth type")),
            },
            Connector::Razorpay => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Razorpay {
                    api_key: api_key.clone(),
                    api_secret: None,
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Razorpay {
                    api_key: api_key.clone(),
                    api_secret: Some(key1.clone()),
                }),
                _ => Err(err("Razorpay requires HeaderKey or BodyKey auth type")),
            },
            Connector::Mollie => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Mollie {
                    api_key: api_key.clone(),
                    profile_token: None,
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Mollie {
                    api_key: api_key.clone(),
                    profile_token: Some(key1.clone()),
                }),
                _ => Err(err("Mollie requires HeaderKey or BodyKey auth type")),
            },
            Connector::Nmi => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Nmi {
                    api_key: api_key.clone(),
                    public_key: None,
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Nmi {
                    api_key: api_key.clone(),
                    public_key: Some(key1.clone()),
                }),
                _ => Err(err("Nmi requires HeaderKey or BodyKey auth type")),
            },
            Connector::Authipay => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1: _,
                    api_secret,
                } => Ok(Self::Authipay {
                    api_key: api_key.clone(),
                    api_secret: api_secret.clone(),
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Authipay {
                    api_key: api_key.clone(),
                    api_secret: key1.clone(),
                }),
                _ => Err(err("Authipay requires SignatureKey or BodyKey auth type")),
            },
            Connector::Bankofamerica => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Bankofamerica {
                    api_key: api_key.clone(),
                    merchant_account: key1.clone(),
                    api_secret: api_secret.clone(),
                }),
                _ => Err(err("Bankofamerica requires SignatureKey auth type")),
            },
            Connector::Bamboraapac => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Bamboraapac {
                    username: api_key.clone(),
                    password: api_secret.clone(),
                    account_number: key1.clone(),
                }),
                _ => Err(err("Bamboraapac requires SignatureKey auth type")),
            },
            Connector::Affirm => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Affirm {
                    public_key: api_key.clone(),
                    private_key: key1.clone(),
                }),
                _ => Err(err("Affirm requires BodyKey auth type")),
            },
            Connector::Barclaycard => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Barclaycard {
                    api_key: api_key.clone(),
                    merchant_account: key1.clone(),
                    api_secret: api_secret.clone(),
                }),
                _ => Err(err("Barclaycard requires SignatureKey auth type")),
            },
            Connector::Tesouro => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Tesouro {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    api_secret: api_secret.clone(),
                }),
                _ => Err(err("Tesouro requires SignatureKey auth type")),
            },
            Connector::Ilixium => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Ilixium {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    api_secret: api_secret.clone(),
                }),
                _ => Err(err("Ilixium requires SignatureKey auth type")),
            },
            Connector::Ecommpay => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Ecommpay {
                    project_id: key1.clone(),
                    secret_key: api_key.clone(),
                }),
                _ => Err(err("Ecommpay requires BodyKey auth type")),
            },
            Connector::JpmorganOrbital => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let orbital_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<JpmorganOrbitalMetadata>(m.clone())
                                .map_err(|_| err("Invalid JP Morgan Orbital metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::JpmorganOrbital {
                        username: api_key.clone(),
                        password: api_secret.clone(),
                        merchant_id: key1.clone(),
                        bin: orbital_meta.as_ref().and_then(|m| m.bin.clone()),
                        terminal_id: orbital_meta.as_ref().and_then(|m| m.terminal_id.clone()),
                    })
                }
                _ => Err(err("JpmorganOrbital requires SignatureKey auth type")),
            },
            Connector::Checkout => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let checkout_metadata = metadata
                        .map(|metadata| {
                            serde_json::from_value::<CheckoutMetadata>(metadata.clone())
                                .map_err(|_| err("Invalid Checkout metadata format"))
                        })
                        .transpose()?;

                    let (connector_client_id, connector_currency_account_id) = checkout_metadata
                        .map(|metadata| {
                            (
                                metadata.connector_client_id,
                                metadata.connector_currency_account_id,
                            )
                        })
                        .unwrap_or_default();
                    Ok(Self::Checkout {
                        api_key: api_key.clone(),
                        api_secret: api_secret.clone(),
                        processing_channel_id: key1.clone(),
                        connector_client_id,
                        connector_currency_account_id,
                    })
                }
                _ => Err(err("Checkout requires SignatureKey auth type")),
            },
            Connector::Dlocal => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Dlocal {
                    x_login: api_key.clone(),
                    x_trans_key: key1.clone(),
                    secret: api_secret.clone(),
                }),
                _ => Err(err("Dlocal requires SignatureKey auth type")),
            },
            Connector::Elavon => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Elavon {
                    ssl_merchant_id: api_key.clone(),
                    ssl_user_id: key1.clone(),
                    ssl_pin: api_secret.clone(),
                    ssl_vendor_id: None,
                }),
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Elavon {
                    ssl_merchant_id: api_key.clone(),
                    ssl_user_id: key1.clone(),
                    ssl_pin: api_secret.clone(),
                    ssl_vendor_id: Some(key2.clone()),
                }),
                _ => Err(err(
                    "Elavon requires SignatureKey, or MultiAuthKey with the vendor ID as key2",
                )),
            },
            Connector::ElavonPg => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::ElavonPg {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    base_url: None,
                }),
                _ => Err(err("ElavonPg requires BodyKey auth type")),
            },
            Connector::Fiserv => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let fiserv_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<FiservMetadata>(m.clone())
                                .map_err(|_| err("Invalid Fiserv metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Fiserv {
                        api_key: api_key.clone(),
                        merchant_account: key1.clone(),
                        api_secret: api_secret.clone(),
                        terminal_id: fiserv_meta.and_then(|m| m.terminal_id),
                    })
                }
                _ => Err(err("Fiserv requires SignatureKey auth type")),
            },
            Connector::Fiservemea => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1: _,
                    api_secret,
                } => Ok(Self::Fiservemea {
                    api_key: api_key.clone(),
                    api_secret: api_secret.clone(),
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Fiservemea {
                    api_key: api_key.clone(),
                    api_secret: key1.clone(),
                }),
                _ => Err(err("Fiservemea requires SignatureKey or BodyKey auth type")),
            },
            Connector::Fiuu => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Fiuu {
                    merchant_id: key1.clone(),
                    verify_key: api_key.clone(),
                    secret_key: api_secret.clone(),
                }),
                _ => Err(err("Fiuu requires SignatureKey auth type")),
            },
            Connector::Getnet => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Getnet {
                    api_key: api_key.clone(),
                    api_secret: api_secret.clone(),
                    seller_id: key1.clone(),
                }),
                _ => Err(err("Getnet requires SignatureKey auth type")),
            },
            Connector::Gigadat => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Gigadat {
                    security_token: api_secret.clone(),
                    access_token: api_key.clone(),
                    campaign_id: key1.clone(),
                }),
                _ => Err(err("Gigadat requires SignatureKey auth type")),
            },
            Connector::Hyperpg => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Hyperpg {
                    username: api_key.clone(),
                    password: key1.clone(),
                    merchant_id: api_secret.clone(),
                }),
                _ => Err(err("Hyperpg requires SignatureKey auth type")),
            },
            Connector::Iatapay => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Iatapay {
                    client_id: api_key.clone(),
                    merchant_id: key1.clone(),
                    client_secret: api_secret.clone(),
                }),
                _ => Err(err("Iatapay requires SignatureKey auth type")),
            },
            Connector::Moneris => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Moneris {
                    client_secret: api_key.clone(),
                    client_id: key1.clone(),
                    merchant_id: api_secret.clone(),
                }),
                _ => Err(err("Moneris requires SignatureKey auth type")),
            },
            Connector::Etisalat => match auth {
                // api_key -> EPG Password, key1 -> EPG UserName,
                // api_secret -> EPG Customer (merchant identifier).
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Etisalat {
                    user_name: api_key.clone(),
                    password: key1.clone(),
                    customer: api_secret.clone(),
                }),
                _ => Err(err("Etisalat requires SignatureKey auth type")),
            },
            Connector::Merchante => match auth {
                // api_key -> Merchante Profile Key (32-char secret),
                // key1    -> Merchante Profile ID  (20-digit merchant id).
                // Mirrors the hyperswitch-prism `ConnectorEnum::Merchante` arm.
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Merchante {
                    profile_key: api_key.clone(),
                    profile_id: key1.clone(),
                }),
                _ => Err(err("Merchante requires BodyKey auth type")),
            },
            Connector::Noon => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Noon {
                    api_key: api_key.clone(),
                    business_identifier: key1.clone(),
                    application_identifier: api_secret.clone(),
                }),
                _ => Err(err("Noon requires SignatureKey auth type")),
            },
            Connector::Novalnet => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Novalnet {
                    product_activation_key: api_key.clone(),
                    payment_access_key: key1.clone(),
                    tariff_id: api_secret.clone(),
                }),
                _ => Err(err("Novalnet requires SignatureKey auth type")),
            },
            Connector::Nsure => {
                // Mirrors `connector_validation`, which accepts both shapes:
                // BodyKey carries the authorization key plus the portal
                // Application ID; HeaderKey carries the key alone, which the
                // connector-service accepts since `app_id` is optional there.
                let (api_key, app_id) = match auth {
                    ConnectorAuthType::BodyKey { api_key, key1 } => {
                        (api_key.clone(), Some(key1.clone()))
                    }
                    ConnectorAuthType::HeaderKey { api_key } => (api_key.clone(), None),
                    _ => return Err(err("Nsure requires BodyKey or HeaderKey auth type")),
                };

                let nsure_meta = metadata
                    .map(|m| {
                        serde_json::from_value::<NsureMetadata>(m.clone())
                            .map_err(|_| err("Invalid Nsure metadata format"))
                    })
                    .transpose()?;

                Ok(Self::Nsure {
                    api_key,
                    app_id,
                    api_version: nsure_meta.and_then(|m| m.api_version),
                })
            }
            Connector::Nuvei => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Nuvei {
                    merchant_id: api_key.clone(),
                    merchant_site_id: key1.clone(),
                    merchant_secret: api_secret.clone(),
                }),
                _ => Err(err("Nuvei requires SignatureKey auth type")),
            },
            Connector::Phonepe => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Phonepe {
                    merchant_id: api_key.clone(),
                    salt_key: key1.clone(),
                    salt_index: api_secret.clone(),
                }),
                _ => Err(err("Phonepe requires SignatureKey auth type")),
            },
            Connector::Redsys => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Redsys {
                    merchant_id: api_key.clone(),
                    terminal_id: key1.clone(),
                    sha256_pwd: api_secret.clone(),
                }),
                _ => Err(err("Redsys requires SignatureKey auth type")),
            },
            Connector::Silverflow => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Silverflow {
                    api_key: api_key.clone(),
                    api_secret: api_secret.clone(),
                    merchant_acceptor_key: key1.clone(),
                }),
                _ => Err(err("Silverflow requires SignatureKey auth type")),
            },
            Connector::Trustpay => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Trustpay {
                    api_key: api_key.clone(),
                    project_id: key1.clone(),
                    secret_key: api_secret.clone(),
                }),
                _ => Err(err("Trustpay requires SignatureKey auth type")),
            },
            Connector::Trustpayments => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Trustpayments {
                    username: api_key.clone(),
                    password: key1.clone(),
                    site_reference: api_secret.clone(),
                }),
                _ => Err(err("Trustpayments requires SignatureKey auth type")),
            },
            Connector::Tsys => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Tsys {
                    device_id: api_key.clone(),
                    transaction_key: key1.clone(),
                    developer_id: api_secret.clone(),
                }),
                _ => Err(err("Tsys requires SignatureKey auth type")),
            },
            Connector::TsysTransit => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let tsys_transit_meta = metadata
                        .map(|meta| {
                            serde_json::from_value::<TsysTransitMetadata>(meta.clone())
                                .map_err(|_| err("Invalid tsys transit metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::TsysTransit {
                        device_id: api_key.clone(),
                        transaction_key: key1.clone(),
                        developer_id: api_secret.clone(),
                        merchant_street_address: tsys_transit_meta
                            .as_ref()
                            .and_then(|metadata| metadata.merchant_street_address.clone()),
                        customer_service_phone_number: tsys_transit_meta
                            .as_ref()
                            .and_then(|metadata| metadata.customer_service_phone_number.clone()),
                        merchant_url: tsys_transit_meta.as_ref().and_then(|metadata| {
                            metadata
                                .merchant_url
                                .as_ref()
                                .map(|merchant_url| merchant_url.to_string())
                        }),
                    })
                }
                _ => Err(err("TsysTransit requires SignatureKey auth type")),
            },
            Connector::Rapidconnect => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let rapidconnect_meta = metadata
                        .ok_or_else(|| err("Rapidconnect requires merchant_details metadata"))
                        .and_then(|meta| {
                            serde_json::from_value::<
                                hyperswitch_connectors::connectors::rapidconnect::transformers::RapidconnectConnectorMetadataObject,
                            >(meta.clone())
                            .map_err(|_| err("Invalid rapidconnect metadata format"))
                        })?;
                    // Only the ecommerce channel is implemented in Prism (no MOTO)
                    let ecommerce = rapidconnect_meta
                        .merchant_details
                        .get(&common_enums::PaymentChannel::Ecommerce)
                        .ok_or_else(|| {
                            err("Rapidconnect metadata is missing merchant_details.ecommerce")
                        })?;
                    let merchant_website_url =
                        ecommerce.merchant_website_url.clone().ok_or_else(|| {
                            err("Rapidconnect metadata is missing merchant_details.ecommerce.merchant_website_url")
                        })?;

                    Ok(Self::Rapidconnect {
                        group_id: api_key.clone(),
                        terminal_id: key1.clone(),
                        tpp_id: api_secret.clone(),
                        payment_channel: RapidconnectPaymentChannel::Ecommerce {
                            merchant_id: ecommerce.merchant_id.clone(),
                            datawire_id: ecommerce.datawire_id.clone(),
                            merchant_website_url,
                        },
                        customer_service_phone_number: rapidconnect_meta
                            .customer_service_phone_number,
                        merchant_category_code: rapidconnect_meta.merchant_category_code,
                        merchant_name: rapidconnect_meta.merchant_name,
                        merchant_street_address: rapidconnect_meta.merchant_street_address,
                        merchant_city: rapidconnect_meta.merchant_city,
                        merchant_state: rapidconnect_meta.merchant_state,
                        merchant_postal_code: rapidconnect_meta.merchant_postal_code,
                    })
                }
                _ => Err(err("Rapidconnect requires SignatureKey auth type")),
            },
            Connector::Wellsfargo => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Wellsfargo {
                    api_key: api_key.clone(),
                    merchant_account: key1.clone(),
                    api_secret: api_secret.clone(),
                }),
                _ => Err(err("Wellsfargo requires SignatureKey auth type")),
            },
            Connector::Worldpay => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Worldpay {
                    username: key1.clone(),
                    password: api_key.clone(),
                    entity_id: api_secret.clone(),
                    merchant_name: None,
                }),
                _ => Err(err("Worldpay requires SignatureKey auth type")),
            },
            Connector::Worldpayxml => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => {
                    let worldpayxml_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<WorldpayxmlMetadata>(m.clone())
                                .map_err(|_| err("Invalid Worldpayxml metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Worldpayxml {
                        api_username: api_key.clone(),
                        api_password: key1.clone(),
                        merchant_code: api_secret.clone(),
                        issuer_id: worldpayxml_meta.as_ref().and_then(|m| m.issuer_id.clone()),
                        organizational_unit_id: worldpayxml_meta
                            .as_ref()
                            .and_then(|m| m.organizational_unit_id.clone()),
                        jwt_mac_key: worldpayxml_meta.as_ref().and_then(|m| m.jwt_mac_key.clone()),
                    })
                }
                _ => Err(err("Worldpayxml requires SignatureKey auth type")),
            },
            Connector::Zift => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Zift {
                    user_name: api_key.clone(),
                    password: api_secret.clone(),
                    account_id: key1.clone(),
                }),
                _ => Err(err("Zift requires SignatureKey auth type")),
            },
            Connector::Forte => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Forte {
                    api_access_id: api_key.clone(),
                    organization_id: key1.clone(),
                    location_id: key2.clone(),
                    api_secret_key: api_secret.clone(),
                }),
                _ => Err(err("Forte requires MultiAuthKey auth type")),
            },
            Connector::GlobalpaymentsRealex => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::GlobalpaymentsRealex {
                    shared_secret: api_key.clone(),
                    merchant_id: key1.clone(),
                    account: key2.clone(),
                    refund_password: api_secret.clone(),
                }),
                _ => Err(err(
                    "GlobalpaymentsRealex requires MultiAuthKey auth type \
                     (api_key = shared secret, key1 = merchant id, key2 = account, \
                     api_secret = refund password)",
                )),
            },
            Connector::Paybox => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Paybox {
                    site: api_key.clone(),
                    rank: key1.clone(),
                    key: api_secret.clone(),
                    merchant_id: key2.clone(),
                }),
                _ => Err(err("Paybox requires MultiAuthKey auth type")),
            },
            Connector::Payhound => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1: _,
                    api_secret,
                } => Ok(Self::Payhound {
                    api_key: api_key.clone(),
                    api_secret: api_secret.clone(),
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Payhound {
                    api_key: api_key.clone(),
                    api_secret: key1.clone(),
                }),
                _ => Err(err("Payhound requires BodyKey or SignatureKey auth type")),
            },
            Connector::Ipay => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Ipay {
                    username: api_key.clone(),
                    password: key1.clone(),
                }),
                _ => Err(err("Ipay requires BodyKey auth type")),
            },
            Connector::Paytm => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Paytm {
                    merchant_id: api_key.clone(),
                    merchant_key: key1.clone(),
                    website: api_secret.clone(),
                    client_id: None,
                }),
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Paytm {
                    merchant_id: api_key.clone(),
                    merchant_key: key1.clone(),
                    website: api_secret.clone(),
                    client_id: Some(key2.clone()),
                }),
                _ => Err(err("Paytm requires SignatureKey or MultiAuthKey auth type")),
            },
            Connector::Volt => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Volt {
                    username: api_key.clone(),
                    password: api_secret.clone(),
                    client_id: key1.clone(),
                    client_secret: key2.clone(),
                }),
                _ => Err(err("Volt requires MultiAuthKey auth type")),
            },
            Connector::Finix => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Finix {
                    finix_user_name: api_key.clone(),
                    finix_password: api_secret.clone(),
                    merchant_identity_id: key2.clone(),
                    merchant_id: key1.clone(),
                }),
                _ => Err(err("Finix requires MultiAuthKey auth type")),
            },
            Connector::Cashtocode => match auth {
                ConnectorAuthType::CurrencyAuthKey { auth_key_map } => Ok(Self::Cashtocode {
                    auth_key_map: auth_key_map.clone(),
                }),
                _ => Err(err("Cashtocode requires CurrencyAuthKey auth type")),
            },
            Connector::Payload => match auth {
                ConnectorAuthType::CurrencyAuthKey { auth_key_map } => Ok(Self::Payload {
                    auth_key_map: auth_key_map.clone(),
                }),
                _ => Err(err("Payload requires CurrencyAuthKey auth type")),
            },
            Connector::Worldpayvantiv => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Worldpayvantiv {
                    user: api_key.clone(),
                    password: api_secret.clone(),
                    merchant_id: Some(key1.clone()),
                    merchant_id_by_currency: None,
                }),
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2: _,
                } => Ok(Self::Worldpayvantiv {
                    user: api_key.clone(),
                    password: api_secret.clone(),
                    merchant_id: Some(key1.clone()),
                    merchant_id_by_currency: None,
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let merchant_id_by_currency = metadata
                        .map(|m| {
                            m.clone()
                                .parse_value::<WorldpayvantivMetadata>("WorldpayvantivMetadata")
                                .change_context(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable("Invalid Worldpayvantiv metadata format")
                        })
                        .transpose()?
                        .and_then(|m| m.merchant_id);
                    Ok(Self::Worldpayvantiv {
                        user: api_key.clone(),
                        password: key1.clone(),
                        merchant_id: None,
                        merchant_id_by_currency,
                    })
                }
                _ => Err(err(
                    "Worldpayvantiv requires SignatureKey, MultiAuthKey or BodyKey auth type",
                )),
            },
            Connector::Payme => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Payme {
                    seller_payme_id: api_key.clone(),
                    payme_client_key: Some(key1.clone()),
                }),
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret: _,
                } => Ok(Self::Payme {
                    seller_payme_id: api_key.clone(),
                    payme_client_key: Some(key1.clone()),
                }),
                _ => Err(err("Payme requires BodyKey or SignatureKey auth type")),
            },
            Connector::Trustly => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Trustly {
                    username: api_key.clone(),
                    password: key1.clone(),
                    private_key: api_secret.clone(),
                }),
                _ => Err(err("Trustly requires SignatureKey auth type")),
            },
            Connector::Itaubank => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Itaubank {
                    client_secret: api_key.clone(),
                    client_id: key1.clone(),
                    certificates: None,
                    private_key: None,
                }),
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Itaubank {
                    client_secret: api_key.clone(),
                    client_id: key1.clone(),
                    certificates: Some(api_secret.clone()),
                    private_key: Some(key2.clone()),
                }),
                _ => Err(err("Itaubank requires BodyKey auth type")),
            },
            Connector::Deutschebank => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Deutschebank {
                    customer_identifier: api_key.clone(),
                    key_id: key1.clone(),
                    signing_private_key: api_secret.clone(),
                    client_certificate_bundle: key2.clone(),
                }),
                _ => Err(err(
                    "Deutsche Bank requires MultiAuthKey auth type \
                     (customer_identifier / key_id / signing_private_key / client_certificate_bundle)",
                )),
            },
            Connector::Imerchantsolutions => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Imerchantsolutions {
                    api_key: api_key.clone(),
                    merchant_id: None,
                }),
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Imerchantsolutions {
                    api_key: api_key.clone(),
                    merchant_id: Some(key1.clone()),
                }),
                _ => Err(err("Imerchantsolutions requires HeaderKey auth type")),
            },
            Connector::AbsaSanlam => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::AbsaSanlam {
                    api_key: api_key.clone(),
                    merchant_id: key1.peek().clone(),
                }),
                _ => Err(err("AbsaSanlam requires BodyKey auth type")),
            },
            Connector::GotymeSanlam =>{
                match connector_account_identifiers {
                    Some(connector_account_identifiers) => {
                        match auth {
                            ConnectorAuthType::HeaderKey { api_key } => Ok(Self::GotymeSanlam {
                                api_key: api_key.clone(),
                                merchant_id: connector_account_identifiers.merchant_id.get_string_repr().to_owned(),
                                profile_id: connector_account_identifiers.profile_id.get_string_repr().to_owned(),
                                connector_id: connector_account_identifiers.merchant_connector_id.get_string_repr().to_owned(),
                            }),
                            // GotymeSanlam requires HeaderKey auth type, but BodyKey support is also kept for backward compatibility
                            ConnectorAuthType::BodyKey { api_key,  .. } => Ok(Self::GotymeSanlam {
                                api_key: api_key.clone(),
                                merchant_id: connector_account_identifiers.merchant_id.get_string_repr().to_owned(),
                                profile_id: connector_account_identifiers.profile_id.get_string_repr().to_owned(),
                                connector_id: connector_account_identifiers.merchant_connector_id.get_string_repr().to_owned(),
                            }),
                            _ => Err(err("GotymeSanlam requires HeaderKey auth type")),
                        }
                    }
                    None => Err(err("Connector account identifiers are required to construct GotymeSanlam connector config")),
                }
            },
            Connector::Payconex => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Payconex {
                    api_key: api_key.clone(),
                    account_id: key1.clone(),
                    base_url: None,
                }),
                _ => Err(err("Payconex requires BodyKey auth type")),
            },
            Connector::Citigate => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Citigate {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    base_url: None,
                }),
                _ => Err(err("Citigate requires BodyKey auth type")),
            },
            // `key1` is Eron's read-only API Key (the `X-Login` on PSync GETs);
            // `api_secret` is the API Signature used as the HMAC-SHA256 key.
            Connector::Eron => match auth {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    key1,
                    api_secret,
                } => Ok(Self::Eron {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    api_secret: api_secret.clone(),
                    base_url: None,
                }),
                _ => Err(err("Eron requires SignatureKey auth type")),
            },
            Connector::Worldpayraft => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => {
                    let metadata = metadata
                        .ok_or_else(|| err("Worldpayraft requires MCA metadata with stp_bank_id and stp_terminal_id"))?;
                    let stp = serde_json::from_value::<WorldpayraftMetadata>(metadata.clone())
                        .map_err(|_| err("Worldpayraft MCA metadata must contain string stp_bank_id and stp_terminal_id fields"))?;
                    Ok(Self::Worldpayraft {
                        license: api_key.clone(),
                        merchant_id: key1.clone(),
                        base_url: None,
                        stp_bank_id: stp.stp_bank_id,
                        stp_terminal_id: stp.stp_terminal_id,
                    })
                },
                _ => Err(err("Worldpayraft requires BodyKey auth type")),
            },
            Connector::Paynearme => match auth {
                ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self::Paynearme {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    base_url: None,
                }),
                _ => Err(err("Paynearme requires BodyKey auth type")),
            },
            Connector::Interpayments => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Interpayments {
                    api_key: api_key.clone(),
                    base_url: None,
                }),
                _ => Err(err("Interpayments requires HeaderKey auth type")),
            },
            Connector::Givepayments => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::Givepayments {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("Givepayments requires HeaderKey auth type")),
            },
            Connector::Juspay => match auth {
                ConnectorAuthType::HeaderKey { api_key } => {
                    let juspay_meta = metadata
                        .map(|meta| {
                            serde_json::from_value::<JuspayMetadata>(meta.clone())
                                .change_context(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable("Invalid Juspay metadata format")
                        })
                        .transpose()?
                        .ok_or_else(|| err("Juspay requires metadata"))?;

                    Ok(Self::from((api_key.clone(), juspay_meta)))
                }
                _ => Err(err("Juspay requires HeaderKey auth type")),
            },
            Connector::Netcetera => {
                let netcetera_meta = metadata
                    .map(|m| {
                        serde_json::from_value::<NetceteraMetadata>(m.clone())
                            .map_err(|_| err("Invalid Netcetera metadata format"))
                    })
                    .transpose()?;
                // The certificate pair is absent when an external vault terminates TLS.
                let (certificate, private_key) = match auth {
                    ConnectorAuthType::CertificateAuth {
                        certificate,
                        private_key,
                    } => (Some(certificate.clone()), Some(private_key.clone())),
                    _ => (None, None),
                };
                Ok(Self::Netcetera {
                    certificate,
                    private_key,
                    merchant_configuration_id: netcetera_meta
                        .as_ref()
                        .and_then(|m| m.merchant_configuration_id.clone()),
                    three_ds_requestor_id: netcetera_meta
                        .as_ref()
                        .and_then(|m| m.three_ds_requestor_id.clone()),
                    three_ds_requestor_name: netcetera_meta
                        .as_ref()
                        .and_then(|m| m.three_ds_requestor_name.clone()),
                    base_url: None,
                })
            }
            Connector::Santander => match auth {
                ConnectorAuthType::CertificateAuth {
                    certificate,
                    private_key,
                } => {
                    let meta_data = metadata
                        .map(|m| {
                            serde_json::from_value::<SantanderPayoutMetadataCompat>(m.clone())
                                .map_err(|_| err("Invalid Santander payout metadata format"))
                        })
                        .transpose()?
                        .ok_or_else(|| err("Santander payout requires metadata"))?
                        .into_inner();
                    Ok(Self::Santander {
                        certificates: certificate.clone(),
                        private_key: private_key.clone(),
                        client_id: meta_data.client_id,
                        client_secret: meta_data.client_secret,
                        workspace_id: meta_data.workspace_id,
                    })
                }
                _ => Err(err("Santander payout requires CertificateAuth auth type")),
            },
            Connector::Mifinity => match auth {
                ConnectorAuthType::HeaderKey { api_key } => {
                    let mifinity_meta = metadata
                        .map(|m| {
                            serde_json::from_value::<MifinityMetadata>(m.clone())
                                .map_err(|_| err("Invalid Mifinity metadata format"))
                        })
                        .transpose()?;

                    Ok(Self::Mifinity {
                        key: api_key.clone(),
                        brand_id: mifinity_meta.as_ref().and_then(|m| m.brand_id.clone()),
                        destination_account_number: mifinity_meta
                            .as_ref()
                            .and_then(|m| m.destination_account_number.clone()),
                    })
                }
                _ => Err(err("Mifinity requires HeaderKey auth type")),
            },
            Connector::Saferpay => match auth {
                ConnectorAuthType::MultiAuthKey {
                    api_key,
                    key1,
                    api_secret,
                    key2,
                } => Ok(Self::Saferpay {
                    api_key: api_key.clone(),
                    key1: key1.clone(),
                    api_secret: api_secret.clone(),
                    key2: key2.clone(),
                }),
                _ => Err(err("Saferpay requires MultiAuthKey auth type")),
            },
            Connector::GlobalpaymentsHeartland => match auth {
                ConnectorAuthType::HeaderKey { api_key } => Ok(Self::GlobalpaymentsHeartland {
                    api_key: api_key.clone(),
                }),
                _ => Err(err("GlobalpaymentsHeartland requires HeaderKey auth type")),
            },
            // --- Unsupported connectors ---
            _ => Err(
                error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(format!(
                        "Connector {} not yet supported for ConnectorSpecificConfig",
                        connector
                    )),
            ),
        }
    }
}

impl From<(Secret<String>, JuspayMetadata)> for ConnectorSpecificConfig {
    fn from((api_key, metadata): (Secret<String>, JuspayMetadata)) -> Self {
        Self::Juspay {
            api_key,
            merchant_id: metadata.merchant_id,
            base_url: metadata.base_url,
            juspay_encryption_public_key: metadata.juspay_encryption_public_key,
            response_decryption_private_key: metadata.response_decryption_private_key,
            card_sync_key_id: metadata.card_sync_key_id,
        }
    }
}

/// Build the X_CONNECTOR_CONFIG header value for any connector
pub fn build_connector_config_header(
    connector: Connector,
    auth_type: &ConnectorAuthType,
    merchant_account_metadata: Option<&serde_json::Value>,
    connector_account_identifiers: Option<&ConnectorAccountIdentifiers>,
) -> RouterResult<Option<String>> {
    let config = ConnectorSpecificConfig::foreign_try_from((
        connector,
        auth_type,
        merchant_account_metadata,
        connector_account_identifiers,
    ))?;

    let config_json = serde_json::to_value(&config)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize connector config to JSON value")?;

    let mut outer_map = serde_json::Map::new();
    outer_map.insert("config".to_string(), config_json);

    let config_string = serde_json::to_string(&outer_map)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize ConnectorSpecificConfig")?;

    Ok(Some(config_string))
}
