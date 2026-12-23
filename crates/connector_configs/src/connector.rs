use std::collections::HashMap;

#[cfg(feature = "payouts")]
use api_models::enums::PayoutConnectors;
use api_models::{
    enums::{
        AuthenticationConnectors, BillingConnectors, Connector, PmAuthConnectors,
        SurchargeConnectors, TaxConnectors,
    },
    merchant_connector_webhook_management::ScopeType,
    payments,
};
use serde::{Deserialize, Serialize};

use crate::common_config::{CardProvider, InputData, Provider, ZenApplePay};

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct PayloadCurrencyAuthKeyType {
    pub api_key: String,
    pub processing_account_id: Option<String>,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Classic {
    pub password_classic: String,
    pub username_classic: String,
    pub merchant_id_classic: String,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Evoucher {
    pub password_evoucher: String,
    pub username_evoucher: String,
    pub merchant_id_evoucher: String,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct CashtoCodeCurrencyAuthKeyType {
    pub classic: Classic,
    pub evoucher: Evoucher,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CurrencyAuthValue {
    CashtoCode(CashtoCodeCurrencyAuthKeyType),
    Payload(PayloadCurrencyAuthKeyType),
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub enum ConnectorAuthType {
    HeaderKey {
        api_key: String,
    },
    BodyKey {
        api_key: String,
        key1: String,
    },
    SignatureKey {
        api_key: String,
        key1: String,
        api_secret: String,
    },
    MultiAuthKey {
        api_key: String,
        key1: String,
        api_secret: String,
        key2: String,
    },
    CurrencyAuthKey {
        auth_key_map: HashMap<String, CurrencyAuthValue>,
    },
    CertificateAuth {
        certificate: String,
        private_key: String,
    },
    #[default]
    NoKey,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum ApplePayTomlConfig {
    Standard(Box<payments::ApplePayMetadata>),
    Zen(ZenApplePay),
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum KlarnaEndpoint {
    Europe,
    NorthAmerica,
    Oceania,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ConfigMerchantAdditionalDetails {
    pub open_banking_recipient_data: Option<InputData>,
    pub account_data: Option<InputData>,
    pub iban: Option<Vec<InputData>>,
    pub bacs: Option<Vec<InputData>>,
    pub connector_recipient_id: Option<InputData>,
    pub wallet_id: Option<InputData>,
    pub faster_payments: Option<Vec<InputData>>,
    pub sepa: Option<Vec<InputData>>,
    pub sepa_instant: Option<Vec<InputData>>,
    pub elixir: Option<Vec<InputData>>,
    pub bankgiro: Option<Vec<InputData>>,
    pub plusgiro: Option<Vec<InputData>>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AccountIdConfigForCard {
    pub three_ds: Option<Vec<InputData>>,
    pub no_three_ds: Option<Vec<InputData>>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AccountIdConfigForRedirect {
    pub three_ds: Option<Vec<InputData>>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]

pub struct AccountIdConfigForApplePay {
    pub encrypt: Option<Vec<InputData>>,
    pub decrypt: Option<Vec<InputData>>,
}

pub type AccountIdConfigForPayout = Vec<InputData>;

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum AccountIDSupportedMethods {
    Payment(AccountIdPaymentSupportedMethods),
    Payout(AccountIdPayoutSupportedMethods),
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AccountIdPaymentSupportedMethods {
    apple_pay: Option<HashMap<String, AccountIdConfigForApplePay>>,
    card: Option<HashMap<String, AccountIdConfigForCard>>,
    interac: Option<HashMap<String, AccountIdConfigForRedirect>>,
    pay_safe_card: Option<HashMap<String, AccountIdConfigForRedirect>>,
    skrill: Option<HashMap<String, AccountIdConfigForRedirect>>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AccountIdPayoutSupportedMethods {
    pay_safe_card: Option<HashMap<String, AccountIdConfigForPayout>>,
}

/// Merchant ID inputs: a single ID or IDs keyed by settlement currency.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum MerchantIdConfig {
    Single(InputData),
    ByCurrency(HashMap<api_models::enums::Currency, InputData>),
}

/// Rapid Connect: Merchant ID and Datawire ID inputs for a payment channel
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct PaymentChannelMerchantDetailsConfig {
    pub merchant_id: InputData,
    pub datawire_id: InputData,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ConfigMetadata {
    pub merchant_config_currency: Option<InputData>,
    pub country_of_incorporation: Option<InputData>,
    pub merchant_account_id: Option<InputData>,
    pub account_name: Option<InputData>,
    pub account_type: Option<InputData>,
    pub terminal_id: Option<InputData>,
    /// JP Morgan Orbital: back-end authorization host selector
    /// ("000001" = Stratus/US, "000002" = Tandem/Canada).
    pub bin: Option<InputData>,
    pub google_pay: Option<Vec<InputData>>,
    pub apple_pay: Option<Vec<InputData>>,
    pub paypal_sdk: Option<Vec<InputData>>,
    pub pix_emv: Option<Vec<InputData>>,
    pub pix_qr: Option<Vec<InputData>>,
    pub pix_automatico_push: Option<Vec<InputData>>,
    pub pix_automatico_qr: Option<Vec<InputData>>,
    pub boleto: Option<Vec<InputData>>,
    pub client_id: Option<InputData>,
    pub client_secret: Option<InputData>,
    pub connector_client_id: Option<InputData>,
    pub connector_currency_account_id: Option<InputData>,
    pub workspace_id: Option<InputData>,
    pub merchant_id: Option<MerchantIdConfig>,
    /// Rapid Connect: Merchant ID and Datawire ID keyed by payment channel
    pub merchant_details:
        Option<HashMap<api_models::enums::PaymentChannel, PaymentChannelMerchantDetailsConfig>>,
    pub endpoint_prefix: Option<InputData>,
    pub mcc: Option<InputData>,
    pub merchant_country_code: Option<InputData>,
    pub merchant_name: Option<InputData>,
    pub acquirer_bin: Option<InputData>,
    pub acquirer_merchant_id: Option<InputData>,
    pub acquirer_country_code: Option<InputData>,
    pub three_ds_requestor_name: Option<InputData>,
    pub three_ds_requestor_id: Option<InputData>,
    pub pull_mechanism_for_external_3ds_enabled: Option<InputData>,
    pub enable_stc: Option<InputData>,
    pub klarna_region: Option<InputData>,
    pub region: Option<InputData>,
    pub pricing_type: Option<InputData>,
    pub source_balance_account: Option<InputData>,
    pub brand_id: Option<InputData>,
    pub destination_account_number: Option<InputData>,
    pub dpa_id: Option<InputData>,
    pub dpa_name: Option<InputData>,
    pub dpa_client_id: Option<InputData>,
    pub locale: Option<InputData>,
    pub card_brands: Option<InputData>,
    pub merchant_category_code: Option<InputData>,
    pub merchant_configuration_id: Option<InputData>,
    pub currency_id: Option<InputData>,
    pub platform_id: Option<InputData>,
    pub ledger_account_id: Option<InputData>,
    pub tenant_id: Option<InputData>,
    pub platform_url: Option<InputData>,
    pub report_group: Option<InputData>,
    pub proxy_url: Option<InputData>,
    pub shop_name: Option<InputData>,
    pub merchant_funding_source: Option<InputData>,
    pub account_id: Option<AccountIDSupportedMethods>,
    pub name: Option<InputData>,
    pub client_merchant_reference_id: Option<InputData>,
    pub merchant_payment_method_route_id: Option<InputData>,
    pub site: Option<InputData>,
    pub purpose_of_payment: Option<InputData>,
    pub organizational_unit_id: Option<InputData>,
    pub issuer_id: Option<InputData>,
    pub jwt_mac_key: Option<InputData>,
    pub company_name: Option<InputData>,
    pub product_name: Option<InputData>,
    pub kid: Option<InputData>,
    pub account_holder_name: Option<InputData>,
    pub private_key: Option<InputData>,
    pub merchant_street_address: Option<InputData>,
    pub customer_service_phone_number: Option<InputData>,
    pub merchant_url: Option<InputData>,
    pub stp_bank_id: Option<InputData>,
    pub stp_terminal_id: Option<InputData>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ConnectorWalletDetailsConfig {
    pub samsung_pay: Option<Vec<InputData>>,
    pub paze: Option<Vec<InputData>>,
    pub google_pay: Option<Vec<InputData>>,
    pub amazon_pay: Option<Vec<InputData>>,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ConnectorWebhookRegisterDetailsConfig {
    pub label: String,
    pub webhook_auto_configuration_supported: bool,
    pub scope_type: Option<ScopeType>,
    pub payment_method_types: Option<Vec<String>>,
    pub event_types: Option<Vec<String>>,
}

/// Determines which Hyperswitch webhook endpoint a connector should use.
/// Dashboard uses this to show the mTLS callback URL only for connectors that
/// verify incoming webhook requests with mTLS.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WebhookUrlType {
    /// Standard webhook endpoint.
    #[default]
    NonMtls,
    /// mTLS-enabled webhook endpoint.
    Mtls,
}

/// Wallet flow, based on who decrypts the wallet token
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WalletFlow {
    /// The wallet token is decrypted by the connector
    Encrypt,
    /// The wallet token is decrypted by Hyperswitch or Merchant
    Decrypt,
}

/// Input to be collected for `pay_via_single_use_token` of a payment method type
#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct PayViaSingleUseTokenInputData {
    /// Wallet flows for which the value has to be collected
    pub flows: Vec<WalletFlow>,
    #[serde(flatten)]
    pub input_data: InputData,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ConnectorTomlConfig {
    pub connector_auth: Option<ConnectorAuthType>,
    pub connector_webhook_details: Option<api_models::admin::MerchantConnectorWebhookDetails>,
    #[serde(default)]
    pub webhook_url_type: WebhookUrlType,
    pub metadata: Option<Box<ConfigMetadata>>,
    pub connector_wallets_details: Option<Box<ConnectorWalletDetailsConfig>>,
    pub connector_webhook_register_details: Option<ConnectorWebhookRegisterDetailsConfig>,
    pub additional_merchant_data: Option<Box<ConfigMerchantAdditionalDetails>>,
    pub credit: Option<Vec<CardProvider>>,
    pub debit: Option<Vec<CardProvider>>,
    pub bank_transfer: Option<Vec<Provider>>,
    pub bank_redirect: Option<Vec<Provider>>,
    pub bank_debit: Option<Vec<Provider>>,
    pub open_banking: Option<Vec<Provider>>,
    pub pay_later: Option<Vec<Provider>>,
    pub wallet: Option<Vec<Provider>>,
    pub crypto: Option<Vec<Provider>>,
    pub reward: Option<Vec<Provider>>,
    pub upi: Option<Vec<Provider>>,
    pub voucher: Option<Vec<Provider>>,
    pub gift_card: Option<Vec<Provider>>,
    pub card_redirect: Option<Vec<Provider>>,
    pub is_verifiable: Option<bool>,
    pub real_time_payment: Option<Vec<Provider>>,
    pub network_token: Option<Vec<Provider>>,
    /// Inputs to be collected for `pay_via_single_use_token`, keyed by payment method type
    pub pay_via_single_use_token:
        Option<HashMap<api_models::enums::PaymentMethodType, PayViaSingleUseTokenInputData>>,
}
#[serde_with::skip_serializing_none]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ConnectorConfig {
    pub absa_sanlam: Option<ConnectorTomlConfig>,
    pub authipay: Option<ConnectorTomlConfig>,
    pub juspaythreedsserver: Option<ConnectorTomlConfig>,
    pub katapult: Option<ConnectorTomlConfig>,
    pub aci: Option<ConnectorTomlConfig>,
    pub adyen: Option<ConnectorTomlConfig>,
    pub affirm: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub adyen_payout: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub adyenplatform_payout: Option<ConnectorTomlConfig>,
    pub airwallex: Option<ConnectorTomlConfig>,
    pub amazonpay: Option<ConnectorTomlConfig>,
    pub archipel: Option<ConnectorTomlConfig>,
    pub authorizedotnet: Option<ConnectorTomlConfig>,
    pub bamboraapac: Option<ConnectorTomlConfig>,
    pub bankofamerica: Option<ConnectorTomlConfig>,
    pub barclaycard: Option<ConnectorTomlConfig>,
    pub billwerk: Option<ConnectorTomlConfig>,
    pub bitpay: Option<ConnectorTomlConfig>,
    pub blackhawknetwork: Option<ConnectorTomlConfig>,
    pub calida: Option<ConnectorTomlConfig>,
    pub bluesnap: Option<ConnectorTomlConfig>,
    pub boku: Option<ConnectorTomlConfig>,
    pub braintree: Option<ConnectorTomlConfig>,
    pub breadpay: Option<ConnectorTomlConfig>,
    pub cardinal: Option<ConnectorTomlConfig>,
    pub cashtocode: Option<ConnectorTomlConfig>,
    pub celero: Option<ConnectorTomlConfig>,
    pub chargebee: Option<ConnectorTomlConfig>,
    pub custombilling: Option<ConnectorTomlConfig>,
    pub checkbook: Option<ConnectorTomlConfig>,
    pub checkout: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub checkout_payout: Option<ConnectorTomlConfig>,
    pub coinbase: Option<ConnectorTomlConfig>,
    pub coingate: Option<ConnectorTomlConfig>,
    pub cryptopay: Option<ConnectorTomlConfig>,
    pub ctp_visa: Option<ConnectorTomlConfig>,
    pub cybersource: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub cybersource_payout: Option<ConnectorTomlConfig>,
    pub iatapay: Option<ConnectorTomlConfig>,
    pub ilixium: Option<ConnectorTomlConfig>,
    pub ecommpay: Option<ConnectorTomlConfig>,
    pub jpmorgan_orbital: Option<ConnectorTomlConfig>,
    pub imerchantsolutions: Option<ConnectorTomlConfig>,
    pub itaubank: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub itaubank_payout: Option<ConnectorTomlConfig>,
    pub opennode: Option<ConnectorTomlConfig>,
    pub bambora: Option<ConnectorTomlConfig>,
    pub cybersourcedecisionmanager: Option<ConnectorTomlConfig>,
    pub datatrans: Option<ConnectorTomlConfig>,
    pub deutschebank: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub deutschebank_payout: Option<ConnectorTomlConfig>,
    pub digitalvirgo: Option<ConnectorTomlConfig>,
    pub dlocal: Option<ConnectorTomlConfig>,
    pub dwolla: Option<ConnectorTomlConfig>,
    pub ebanx_payout: Option<ConnectorTomlConfig>,
    pub elavon: Option<ConnectorTomlConfig>,
    pub elavon_pg: Option<ConnectorTomlConfig>,
    pub envoy: Option<ConnectorTomlConfig>,
    pub etisalat: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub envoy_payout: Option<ConnectorTomlConfig>,
    pub facilitapay: Option<ConnectorTomlConfig>,
    pub finix: Option<ConnectorTomlConfig>,
    pub fiserv: Option<ConnectorTomlConfig>,
    pub fiservcommercehub: Option<ConnectorTomlConfig>,
    pub fiservemea: Option<ConnectorTomlConfig>,
    pub fiuu: Option<ConnectorTomlConfig>,
    pub flexiti: Option<ConnectorTomlConfig>,
    pub forte: Option<ConnectorTomlConfig>,
    pub getnet: Option<ConnectorTomlConfig>,
    pub gigadat: Option<ConnectorTomlConfig>,
    pub givepayments: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub gigadat_payout: Option<ConnectorTomlConfig>,
    pub globalpay: Option<ConnectorTomlConfig>,
    pub globalpayments_heartland: Option<ConnectorTomlConfig>,
    pub globalpayments_realex: Option<ConnectorTomlConfig>,
    pub globepay: Option<ConnectorTomlConfig>,
    pub gocardless: Option<ConnectorTomlConfig>,
    pub gotyme_sanlam: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub gotyme_sanlam_payout: Option<ConnectorTomlConfig>,
    pub gpayments: Option<ConnectorTomlConfig>,
    pub hipay: Option<ConnectorTomlConfig>,
    pub hyperpg: Option<ConnectorTomlConfig>,
    pub helcim: Option<ConnectorTomlConfig>,
    pub hyperswitch_vault: Option<ConnectorTomlConfig>,
    pub hyperwallet: Option<ConnectorTomlConfig>,
    pub inespay: Option<ConnectorTomlConfig>,
    pub interpayments: Option<ConnectorTomlConfig>,
    pub ipay: Option<ConnectorTomlConfig>,
    pub jpmorgan: Option<ConnectorTomlConfig>,
    pub klarna: Option<ConnectorTomlConfig>,
    pub loonio: Option<ConnectorTomlConfig>,
    pub merchante: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub loonio_payout: Option<ConnectorTomlConfig>,
    pub mifinity: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub mifinity_payout: Option<ConnectorTomlConfig>,
    pub mollie: Option<ConnectorTomlConfig>,
    pub moneris: Option<ConnectorTomlConfig>,
    pub mpgs: Option<ConnectorTomlConfig>,
    pub multisafepay: Option<ConnectorTomlConfig>,
    pub nexinets: Option<ConnectorTomlConfig>,
    pub nexixpay: Option<ConnectorTomlConfig>,
    pub payconex: Option<ConnectorTomlConfig>,
    pub citigate: Option<ConnectorTomlConfig>,
    pub eron: Option<ConnectorTomlConfig>,
    pub nmi: Option<ConnectorTomlConfig>,
    pub nomupay_payout: Option<ConnectorTomlConfig>,
    pub noon: Option<ConnectorTomlConfig>,
    pub nordea: Option<ConnectorTomlConfig>,
    pub novalnet: Option<ConnectorTomlConfig>,
    pub nuvei_payout: Option<ConnectorTomlConfig>,
    pub nuvei: Option<ConnectorTomlConfig>,
    pub paybox: Option<ConnectorTomlConfig>,
    pub paydotcom: Option<ConnectorTomlConfig>,
    pub payhound: Option<ConnectorTomlConfig>,
    pub payload: Option<ConnectorTomlConfig>,
    pub payme: Option<ConnectorTomlConfig>,
    pub paynearme: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub payone_payout: Option<ConnectorTomlConfig>,
    pub paypal: Option<ConnectorTomlConfig>,
    pub paysafe: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub paysafe_payout: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub paypal_payout: Option<ConnectorTomlConfig>,
    pub paystack: Option<ConnectorTomlConfig>,
    pub paytm: Option<ConnectorTomlConfig>,
    pub payu: Option<ConnectorTomlConfig>,
    pub peachpayments: Option<ConnectorTomlConfig>,
    pub payjustnow: Option<ConnectorTomlConfig>,
    pub payjustnowinstore: Option<ConnectorTomlConfig>,
    pub phonepe: Option<ConnectorTomlConfig>,
    pub placetopay: Option<ConnectorTomlConfig>,
    pub plaid: Option<ConnectorTomlConfig>,
    pub powertranz: Option<ConnectorTomlConfig>,
    pub prophetpay: Option<ConnectorTomlConfig>,
    pub rapidconnect: Option<ConnectorTomlConfig>,
    pub razorpay: Option<ConnectorTomlConfig>,
    pub recurly: Option<ConnectorTomlConfig>,
    pub riskified: Option<ConnectorTomlConfig>,
    pub rapyd: Option<ConnectorTomlConfig>,
    pub redsys: Option<ConnectorTomlConfig>,
    pub revolv3: Option<ConnectorTomlConfig>,
    pub betterpayment: Option<ConnectorTomlConfig>,
    pub saferpay: Option<ConnectorTomlConfig>,
    pub sanlam_payshield: Option<ConnectorTomlConfig>,
    pub santander: Option<ConnectorTomlConfig>,
    pub santander_payout: Option<ConnectorTomlConfig>,
    pub shift4: Option<ConnectorTomlConfig>,
    pub sift: Option<ConnectorTomlConfig>,
    pub silverflow: Option<ConnectorTomlConfig>,
    pub stripe: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub stripe_payout: Option<ConnectorTomlConfig>,
    pub stripebilling: Option<ConnectorTomlConfig>,
    pub nsure: Option<ConnectorTomlConfig>,
    pub signifyd: Option<ConnectorTomlConfig>,
    pub tersouro: Option<ConnectorTomlConfig>,
    pub tokenex: Option<ConnectorTomlConfig>,
    pub tokenio: Option<ConnectorTomlConfig>,
    pub truelayer: Option<ConnectorTomlConfig>,
    pub trustly: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub truelayer_payout: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub trustly_payout: Option<ConnectorTomlConfig>,
    pub trustpay: Option<ConnectorTomlConfig>,
    pub trustpayments: Option<ConnectorTomlConfig>,
    pub threedsecureio: Option<ConnectorTomlConfig>,
    pub netcetera: Option<ConnectorTomlConfig>,
    pub tsys: Option<ConnectorTomlConfig>,
    pub tsys_transit: Option<ConnectorTomlConfig>,
    pub vgs: Option<ConnectorTomlConfig>,
    pub volt: Option<ConnectorTomlConfig>,
    pub wellsfargo: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub wise_payout: Option<ConnectorTomlConfig>,
    pub worldline: Option<ConnectorTomlConfig>,
    pub worldpay: Option<ConnectorTomlConfig>,
    pub worldpaymodular: Option<ConnectorTomlConfig>,
    pub worldpayraft: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub worldpay_payout: Option<ConnectorTomlConfig>,
    pub worldpayvantiv: Option<ConnectorTomlConfig>,
    pub worldpayxml: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub worldpayxml_payout: Option<ConnectorTomlConfig>,
    pub xendit: Option<ConnectorTomlConfig>,
    pub zift: Option<ConnectorTomlConfig>,
    pub square: Option<ConnectorTomlConfig>,
    pub stax: Option<ConnectorTomlConfig>,
    pub dummy_connector: Option<ConnectorTomlConfig>,
    pub stripe_test: Option<ConnectorTomlConfig>,
    pub paypal_test: Option<ConnectorTomlConfig>,
    pub zen: Option<ConnectorTomlConfig>,
    pub zsl: Option<ConnectorTomlConfig>,
    pub taxjar: Option<ConnectorTomlConfig>,
    pub tesouro: Option<ConnectorTomlConfig>,
    pub ctp_mastercard: Option<ConnectorTomlConfig>,
    pub unified_authentication_service: Option<ConnectorTomlConfig>,
    #[cfg(feature = "payouts")]
    pub eron_payout: Option<ConnectorTomlConfig>,
}

impl ConnectorConfig {
    fn new() -> Result<Self, String> {
        let config_str = if cfg!(feature = "production") {
            include_str!("../toml/production.toml")
        } else if cfg!(feature = "sandbox") {
            include_str!("../toml/sandbox.toml")
        } else {
            include_str!("../toml/development.toml")
        };
        let config = toml::from_str::<Self>(config_str);
        match config {
            Ok(data) => Ok(data),
            Err(err) => Err(err.to_string()),
        }
    }

    #[cfg(feature = "payouts")]
    pub fn get_payout_connector_config(
        connector: PayoutConnectors,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            PayoutConnectors::Adyen => Ok(connector_data.adyen_payout),
            PayoutConnectors::Adyenplatform => Ok(connector_data.adyenplatform_payout),
            PayoutConnectors::Checkout => Ok(connector_data.checkout_payout),
            PayoutConnectors::Cybersource => Ok(connector_data.cybersource_payout),
            PayoutConnectors::Deutschebank => Ok(connector_data.deutschebank_payout),
            PayoutConnectors::Ebanx => Ok(connector_data.ebanx_payout),
            PayoutConnectors::Gigadat => Ok(connector_data.gigadat_payout),
            PayoutConnectors::Loonio => Ok(connector_data.loonio_payout),
            PayoutConnectors::Nomupay => Ok(connector_data.nomupay_payout),
            PayoutConnectors::Nuvei => Ok(connector_data.nuvei_payout),
            PayoutConnectors::Payone => Ok(connector_data.payone_payout),
            PayoutConnectors::Paypal => Ok(connector_data.paypal_payout),
            PayoutConnectors::Stripe => Ok(connector_data.stripe_payout),
            PayoutConnectors::Truelayer => Ok(connector_data.truelayer_payout),
            PayoutConnectors::Trustly => Ok(connector_data.trustly_payout),
            PayoutConnectors::Wise => Ok(connector_data.wise_payout),
            PayoutConnectors::Worldpay => Ok(connector_data.worldpay_payout),
            PayoutConnectors::Worldpayxml => Ok(connector_data.worldpayxml_payout),
            PayoutConnectors::Envoy => Ok(connector_data.envoy_payout),
            PayoutConnectors::Itaubank => Ok(connector_data.itaubank_payout),
            PayoutConnectors::Santander => Ok(connector_data.santander_payout),
            PayoutConnectors::GotymeSanlam => Ok(connector_data.gotyme_sanlam_payout),
            PayoutConnectors::Mifinity => Ok(connector_data.mifinity_payout),
            PayoutConnectors::Paysafe => Ok(connector_data.paysafe_payout),
            PayoutConnectors::Eron => Ok(connector_data.eron_payout),
        }
    }

    pub fn get_billing_connector_config(
        connector: BillingConnectors,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            BillingConnectors::Chargebee => Ok(connector_data.chargebee),
            BillingConnectors::Stripebilling => Ok(connector_data.stripebilling),
            BillingConnectors::Recurly => Ok(connector_data.recurly),
            BillingConnectors::Custombilling => Ok(connector_data.custombilling),
            #[cfg(feature = "dummy_connector")]
            BillingConnectors::DummyBillingConnector => Ok(connector_data.dummy_connector),
        }
    }

    pub fn get_authentication_connector_config(
        connector: AuthenticationConnectors,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            AuthenticationConnectors::Threedsecureio => Ok(connector_data.threedsecureio),
            AuthenticationConnectors::Netcetera => Ok(connector_data.netcetera),
            AuthenticationConnectors::Gpayments => Ok(connector_data.gpayments),
            AuthenticationConnectors::CtpMastercard => Ok(connector_data.ctp_mastercard),
            AuthenticationConnectors::CtpVisa => Ok(connector_data.ctp_visa),
            AuthenticationConnectors::UnifiedAuthenticationService => {
                Ok(connector_data.unified_authentication_service)
            }
            AuthenticationConnectors::Juspaythreedsserver => Ok(connector_data.juspaythreedsserver),
            AuthenticationConnectors::Cardinal => Ok(connector_data.cardinal),
        }
    }

    pub fn get_tax_processor_config(
        connector: TaxConnectors,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            TaxConnectors::Taxjar => Ok(connector_data.taxjar),
        }
    }

    pub fn get_surcharge_processor_config(
        connector: SurchargeConnectors,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            SurchargeConnectors::Interpayments => Ok(connector_data.interpayments),
        }
    }

    pub fn get_pm_authentication_processor_config(
        connector: PmAuthConnectors,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            PmAuthConnectors::Plaid => Ok(connector_data.plaid),
        }
    }

    pub fn get_connector_config(
        connector: Connector,
    ) -> Result<Option<ConnectorTomlConfig>, String> {
        let connector_data = Self::new()?;
        match connector {
            Connector::AbsaSanlam => Ok(connector_data.absa_sanlam),
            Connector::Aci => Ok(connector_data.aci),
            Connector::Authipay => Ok(connector_data.authipay),
            Connector::Adyen => Ok(connector_data.adyen),
            Connector::Affirm => Ok(connector_data.affirm),
            Connector::Adyenplatform => Err("Use get_payout_connector_config".to_string()),
            Connector::Airwallex => Ok(connector_data.airwallex),
            Connector::Amazonpay => Ok(connector_data.amazonpay),
            Connector::Archipel => Ok(connector_data.archipel),
            Connector::Authorizedotnet => Ok(connector_data.authorizedotnet),
            Connector::Bamboraapac => Ok(connector_data.bamboraapac),
            Connector::Bankofamerica => Ok(connector_data.bankofamerica),
            Connector::Barclaycard => Ok(connector_data.barclaycard),
            Connector::Billwerk => Ok(connector_data.billwerk),
            Connector::Bitpay => Ok(connector_data.bitpay),
            Connector::Bluesnap => Ok(connector_data.bluesnap),
            Connector::Calida => Ok(connector_data.calida),
            Connector::Blackhawknetwork => Ok(connector_data.blackhawknetwork),
            Connector::Boku => Ok(connector_data.boku),
            Connector::Braintree => Ok(connector_data.braintree),
            Connector::Breadpay => Ok(connector_data.breadpay),
            Connector::Cashtocode => Ok(connector_data.cashtocode),
            Connector::Cardinal => Ok(connector_data.cardinal),
            Connector::Celero => Ok(connector_data.celero),
            Connector::Chargebee => Ok(connector_data.chargebee),
            Connector::Checkbook => Ok(connector_data.checkbook),
            Connector::Checkout => Ok(connector_data.checkout),
            Connector::Coinbase => Ok(connector_data.coinbase),
            Connector::Coingate => Ok(connector_data.coingate),
            Connector::Cryptopay => Ok(connector_data.cryptopay),
            Connector::CtpVisa => Ok(connector_data.ctp_visa),
            Connector::Custombilling => Ok(connector_data.custombilling),
            Connector::Cybersource => Ok(connector_data.cybersource),
            Connector::Cybersourcedecisionmanager => Ok(connector_data.cybersourcedecisionmanager),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyBillingConnector => Ok(connector_data.dummy_connector),
            Connector::Iatapay => Ok(connector_data.iatapay),
            Connector::Itaubank => Ok(connector_data.itaubank),
            Connector::Opennode => Ok(connector_data.opennode),
            Connector::Bambora => Ok(connector_data.bambora),
            Connector::Datatrans => Ok(connector_data.datatrans),
            Connector::Deutschebank => Ok(connector_data.deutschebank),
            Connector::Digitalvirgo => Ok(connector_data.digitalvirgo),
            Connector::Dlocal => Ok(connector_data.dlocal),
            Connector::Dwolla => Ok(connector_data.dwolla),
            Connector::Envoy => Ok(connector_data.envoy),
            Connector::Ebanx => Ok(connector_data.ebanx_payout),
            Connector::Elavon => Ok(connector_data.elavon),
            Connector::Etisalat => Ok(connector_data.etisalat),
            Connector::ElavonPg => Ok(connector_data.elavon_pg),
            Connector::Facilitapay => Ok(connector_data.facilitapay),
            Connector::Finix => Ok(connector_data.finix),
            Connector::Fiserv => Ok(connector_data.fiserv),
            Connector::Fiservemea => Ok(connector_data.fiservemea),
            Connector::Fiservcommercehub => Ok(connector_data.fiservcommercehub),
            Connector::Fiuu => Ok(connector_data.fiuu),
            Connector::Flexiti => Ok(connector_data.flexiti),
            Connector::Forte => Ok(connector_data.forte),
            Connector::Getnet => Ok(connector_data.getnet),
            Connector::Gigadat => Ok(connector_data.gigadat),
            Connector::Globalpay => Ok(connector_data.globalpay),
            Connector::GlobalpaymentsHeartland => Ok(connector_data.globalpayments_heartland),
            Connector::GlobalpaymentsRealex => Ok(connector_data.globalpayments_realex),
            Connector::Globepay => Ok(connector_data.globepay),
            Connector::Gocardless => Ok(connector_data.gocardless),
            Connector::GotymeSanlam => Ok(connector_data.gotyme_sanlam),
            Connector::Gpayments => Ok(connector_data.gpayments),
            Connector::Hipay => Ok(connector_data.hipay),
            Connector::HyperswitchVault => Ok(connector_data.hyperswitch_vault),
            Connector::Hyperpg => Ok(connector_data.hyperpg),
            Connector::Helcim => Ok(connector_data.helcim),
            Connector::Inespay => Ok(connector_data.inespay),
            Connector::Ipay => Ok(connector_data.ipay),
            Connector::Jpmorgan => Ok(connector_data.jpmorgan),
            Connector::Juspay => Err("Configured through application config".to_string()),
            Connector::Juspaythreedsserver => Ok(connector_data.juspaythreedsserver),
            Connector::Klarna => Ok(connector_data.klarna),
            Connector::Loonio => Ok(connector_data.loonio),
            Connector::Merchante => Ok(connector_data.merchante),
            Connector::Mifinity => Ok(connector_data.mifinity),
            Connector::Mollie => Ok(connector_data.mollie),
            Connector::Moneris => Ok(connector_data.moneris),
            Connector::Multisafepay => Ok(connector_data.multisafepay),
            Connector::Nexinets => Ok(connector_data.nexinets),
            Connector::Nexixpay => Ok(connector_data.nexixpay),
            Connector::Prophetpay => Ok(connector_data.prophetpay),
            Connector::Nmi => Ok(connector_data.nmi),
            Connector::Nordea => Ok(connector_data.nordea),
            Connector::Nomupay => Err("Use get_payout_connector_config".to_string()),
            Connector::Novalnet => Ok(connector_data.novalnet),
            Connector::Noon => Ok(connector_data.noon),
            Connector::Nuvei => Ok(connector_data.nuvei),
            Connector::Paybox => Ok(connector_data.paybox),
            Connector::Paydotcom => Ok(connector_data.paydotcom),
            Connector::Payhound => Ok(connector_data.payhound),
            Connector::Payload => Ok(connector_data.payload),
            Connector::Payme => Ok(connector_data.payme),
            Connector::Paynearme => Ok(connector_data.paynearme),
            Connector::Payone => Err("Use get_payout_connector_config".to_string()),
            Connector::Paypal => Ok(connector_data.paypal),
            Connector::Paysafe => Ok(connector_data.paysafe),
            Connector::Paystack => Ok(connector_data.paystack),
            Connector::Payu => Ok(connector_data.payu),
            Connector::Peachpayments => Ok(connector_data.peachpayments),
            Connector::Placetopay => Ok(connector_data.placetopay),
            Connector::Plaid => Ok(connector_data.plaid),
            Connector::Powertranz => Ok(connector_data.powertranz),
            Connector::Razorpay => Ok(connector_data.razorpay),
            Connector::Rapyd => Ok(connector_data.rapyd),
            Connector::Recurly => Ok(connector_data.recurly),
            Connector::Redsys => Ok(connector_data.redsys),
            Connector::Revolv3 => Ok(connector_data.revolv3),
            Connector::Riskified => Ok(connector_data.riskified),
            Connector::Betterpayment => Ok(connector_data.betterpayment),
            Connector::Saferpay => Ok(connector_data.saferpay),
            Connector::SanlamPayshield => Ok(connector_data.sanlam_payshield),
            Connector::Santander => Ok(connector_data.santander),
            Connector::Shift4 => Ok(connector_data.shift4),
            Connector::Nsure => Ok(connector_data.nsure),
            Connector::Signifyd => Ok(connector_data.signifyd),
            Connector::Silverflow => Ok(connector_data.silverflow),
            Connector::Square => Ok(connector_data.square),
            Connector::Stax => Ok(connector_data.stax),
            Connector::Stripe => Ok(connector_data.stripe),
            Connector::Stripebilling => Ok(connector_data.stripebilling),
            Connector::Tesouro => Ok(connector_data.tesouro),
            Connector::Tokenex => Ok(connector_data.tokenex),
            Connector::Tokenio => Ok(connector_data.tokenio),
            Connector::Truelayer => Ok(connector_data.truelayer),
            Connector::Trustly => Ok(connector_data.trustly),
            Connector::Trustpay => Ok(connector_data.trustpay),
            Connector::Trustpayments => Ok(connector_data.trustpayments),
            Connector::Threedsecureio => Ok(connector_data.threedsecureio),
            Connector::Taxjar => Ok(connector_data.taxjar),
            Connector::Interpayments => Ok(connector_data.interpayments),
            Connector::Tsys => Ok(connector_data.tsys),
            Connector::TsysTransit => Ok(connector_data.tsys_transit),
            Connector::Vgs => Ok(connector_data.vgs),
            Connector::Volt => Ok(connector_data.volt),
            Connector::Wellsfargo => Ok(connector_data.wellsfargo),
            Connector::Wise => Err("Use get_payout_connector_config".to_string()),
            Connector::Worldline => Ok(connector_data.worldline),
            Connector::Worldpay => Ok(connector_data.worldpay),
            Connector::Worldpaymodular => Ok(connector_data.worldpaymodular),
            Connector::Worldpayraft => Ok(connector_data.worldpayraft),
            Connector::Worldpayvantiv => Ok(connector_data.worldpayvantiv),
            Connector::Worldpayxml => Ok(connector_data.worldpayxml),
            Connector::Zen => Ok(connector_data.zen),
            Connector::Zsl => Ok(connector_data.zsl),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector1 => Ok(connector_data.dummy_connector),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector2 => Ok(connector_data.dummy_connector),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector3 => Ok(connector_data.dummy_connector),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector4 => Ok(connector_data.stripe_test),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector5 => Ok(connector_data.dummy_connector),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector6 => Ok(connector_data.dummy_connector),
            #[cfg(feature = "dummy_connector")]
            Connector::DummyConnector7 => Ok(connector_data.paypal_test),
            Connector::Netcetera => Ok(connector_data.netcetera),
            Connector::CtpMastercard => Ok(connector_data.ctp_mastercard),
            Connector::Xendit => Ok(connector_data.xendit),
            Connector::Paytm => Ok(connector_data.paytm),
            Connector::Payconex => Ok(connector_data.payconex),
            Connector::Citigate => Ok(connector_data.citigate),
            Connector::Eron => Ok(connector_data.eron),
            Connector::Zift => Ok(connector_data.zift),
            Connector::Phonepe => Ok(connector_data.phonepe),
            Connector::Payjustnow => Ok(connector_data.payjustnow),
            Connector::Payjustnowinstore => Ok(connector_data.payjustnowinstore),
            Connector::Imerchantsolutions => Ok(connector_data.imerchantsolutions),
            Connector::Ilixium => Ok(connector_data.ilixium),
            Connector::Ecommpay => Ok(connector_data.ecommpay),
            Connector::JpmorganOrbital => Ok(connector_data.jpmorgan_orbital),
            Connector::Givepayments => Ok(connector_data.givepayments),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ConnectorConfig;
    use crate::common_config::ApiModelMetaData;

    fn ctp_visa_metadata(config: &'static str) -> serde_json::Value {
        // Parsing the whole config overflows the default 2 MiB test thread stack.
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let config = toml::from_str::<ConnectorConfig>(config).unwrap();
                let metadata = config
                    .ctp_visa
                    .and_then(|ctp_visa| ctp_visa.metadata)
                    .unwrap();
                serde_json::to_value(metadata).unwrap()
            })
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn ctp_visa_metadata_keeps_dpa_client_id() {
        // production.toml is left out until its santander entry parses again.
        for (name, config) in [
            ("development", include_str!("../toml/development.toml")),
            ("sandbox", include_str!("../toml/sandbox.toml")),
        ] {
            let metadata = ctp_visa_metadata(config);

            assert!(
                metadata.get("dpa_client_id").is_some(),
                "dpa_client_id dropped from ctp_visa metadata in {name}.toml"
            );
        }
    }

    #[test]
    fn dashboard_metadata_keeps_dpa_client_id() {
        let metadata: ApiModelMetaData =
            serde_json::from_value(serde_json::json!({ "dpa_client_id": "client_123" })).unwrap();

        let metadata = serde_json::to_value(metadata).unwrap();

        assert_eq!(
            metadata.get("dpa_client_id"),
            Some(&serde_json::json!("client_123"))
        );
    }
}
