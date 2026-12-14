use std::collections::HashSet;

use smithy::SmithyModel;
use utoipa::ToSchema;

#[cfg(feature = "payouts")]
use super::enums;
pub use super::enums::{AuthenticationType, PaymentMethod, PayoutType};
pub use crate::PaymentMethodType;

// A connector is an integration to fulfill payments
#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    PartialEq,
    ToSchema,
    serde::Deserialize,
    serde::Serialize,
    strum::VariantNames,
    strum::EnumIter,
    strum::Display,
    strum::EnumString,
    Hash,
    SmithyModel,
)]
#[cfg_attr(feature = "diesel", router_derive::diesel_enum(storage_type = "text"))]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum Connector {
    AbsaSanlam,
    Authipay,
    Adyenplatform,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "stripe_billing_test")]
    #[strum(serialize = "stripe_billing_test")]
    DummyBillingConnector,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "phonypay")]
    #[strum(serialize = "phonypay")]
    DummyConnector1,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "fauxpay")]
    #[strum(serialize = "fauxpay")]
    DummyConnector2,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "pretendpay")]
    #[strum(serialize = "pretendpay")]
    DummyConnector3,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "stripe_test")]
    #[strum(serialize = "stripe_test")]
    DummyConnector4,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "adyen_test")]
    #[strum(serialize = "adyen_test")]
    DummyConnector5,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "checkout_test")]
    #[strum(serialize = "checkout_test")]
    DummyConnector6,
    #[cfg(feature = "dummy_connector")]
    #[serde(rename = "paypal_test")]
    #[strum(serialize = "paypal_test")]
    DummyConnector7,
    Aci,
    Adyen,
    Affirm,
    Airwallex,
    Amazonpay,
    Archipel,
    Authorizedotnet,
    Bambora,
    Bamboraapac,
    Bankofamerica,
    Barclaycard,
    Betterpayment,
    Billwerk,
    Bitpay,
    Bluesnap,
    Blackhawknetwork,
    #[serde(alias = "bluecode")]
    Calida,
    Boku,
    Braintree,
    Breadpay,
    Cardinal,
    Cashtocode,
    Celero,
    Chargebee,
    Checkbook,
    Checkout,
    Citigate,
    Coinbase,
    Coingate,
    Custombilling,
    Cryptopay,
    CtpMastercard,
    CtpVisa,
    Cybersource,
    Cybersourcedecisionmanager,
    D24,
    Datatrans,
    Deutschebank,
    Digitalvirgo,
    Dlocal,
    Dwolla,
    Ebanx,
    Ecommpay,
    Envoy,
    Elavon,
    Etisalat,
    ElavonPg,
    Facilitapay,
    Finix,
    Fiserv,
    Fiservemea,
    Fiservcommercehub,
    Fiuu,
    Flexiti,
    Forte,
    Getnet,
    Gigadat,
    Givepayments,
    Globalpay,
    GlobalpaymentsHeartland,
    GlobalpaymentsRealex,
    Globepay,
    Gocardless,
    GotymeSanlam,
    Gpayments,
    Hipay,
    Helcim,
    Hyperpg,
    HyperswitchVault,
    // Hyperwallet, added as template code for future usage
    Interpayments,
    Inespay,
    Iatapay,
    Ilixium,
    Imerchantsolutions,
    Ipay,
    Itaubank,
    Jpmorgan,
    JpmorganOrbital,
    Juspay,
    Juspaythreedsserver,
    Klarna,
    Loonio,
    Merchante,
    Mifinity,
    Mollie,
    Moneris,
    Multisafepay,
    Netcetera,
    Nexinets,
    Nexixpay,
    Nmi,
    Nomupay,
    Noon,
    Nordea,
    Novalnet,
    Nuvei,
    // Opayo, added as template code for future usage
    Opennode,
    Paybox,
    Paydotcom,
    Payhound,
    // Payeezy, As psync and rsync are not supported by this connector, it is added as template code for future usage
    Payload,
    Payme,
    Paynearme,
    Payone,
    Paypal,
    Paysafe,
    Paystack,
    Paytm,
    Payconex,
    Payu,
    Peachpayments,
    Payjustnow,
    Payjustnowinstore,
    Phonepe,
    Placetopay,
    Powertranz,
    Prophetpay,
    Rapyd,
    Razorpay,
    Recurly,
    Redsys,
    Revolv3,
    Saferpay,
    Santander,
    Shift4,
    Silverflow,
    Square,
    Stax,
    Stripe,
    Stripebilling,
    Taxjar,
    Threedsecureio,
    // Tokenio,
    //Thunes,
    Tesouro,
    Tokenex,
    Tokenio,
    Trustly,
    Truelayer,
    Trustpay,
    Trustpayments,
    Tsys,
    TsysTransit,
    // UnifiedAuthenticationService,
    Vgs,
    Volt,
    Wellsfargo,
    // Wellsfargopayout,
    Wise,
    Worldline,
    Worldpay,
    Worldpayraft,
    Worldpayvantiv,
    Worldpayxml,
    Worldpaymodular,
    Signifyd,
    Nsure,
    Plaid,
    Riskified,
    SanlamPayshield,
    Xendit,
    Zen,
    Zift,
    Zsl,
}

impl Connector {
    #[cfg(feature = "payouts")]
    pub fn supports_instant_payout(self, payout_method: Option<PayoutType>) -> bool {
        matches!(
            (self, payout_method),
            (Self::Paypal, Some(PayoutType::Wallet))
                | (Self::Checkout, _)
                | (Self::Envoy, _)
                | (_, Some(PayoutType::Card))
                | (Self::Adyenplatform, _)
                | (Self::Nomupay, _)
                | (Self::Loonio, _)
                | (Self::Truelayer, _)
                | (Self::Trustly, _)
                | (Self::GotymeSanlam, _)
                | (Self::Worldpay, Some(PayoutType::Wallet))
                | (Self::Worldpayxml, Some(PayoutType::Wallet))
                | (Self::Itaubank, Some(PayoutType::Bank))
                | (Self::Deutschebank, Some(PayoutType::Bank))
                | (Self::Mifinity, Some(PayoutType::Wallet | PayoutType::Bank))
                | (Self::Paysafe, Some(PayoutType::GiftCard))
        )
    }
    #[cfg(feature = "payouts")]
    pub fn supports_create_recipient(
        self,
        payout_method: Option<PayoutType>,
        is_passthrough: bool,
    ) -> bool {
        if matches!(self, Self::Mifinity) {
            false
        } else if matches!(self, Self::Trustly) {
            !is_passthrough
        } else {
            matches!(payout_method, Some(PayoutType::Bank))
                || matches!(
                    (self, payout_method),
                    (Self::Paysafe, Some(PayoutType::GiftCard))
                )
        }
    }
    #[cfg(feature = "payouts")]
    pub fn supports_payout_eligibility(
        self,
        execution_kind: enums::PayoutExecutionKind,
        payout_method: Option<PayoutType>,
    ) -> bool {
        match execution_kind {
            enums::PayoutExecutionKind::Normal => matches!(
                (self, payout_method),
                (_, Some(PayoutType::Card)) | (Self::Deutschebank, Some(PayoutType::Bank))
            ),
            enums::PayoutExecutionKind::ExternalVaultProxy => {
                matches!((self, payout_method), (Self::Adyen, Some(PayoutType::Card)))
            }
        }
    }
    #[cfg(feature = "payouts")]
    pub fn requires_source_bank_data_for_sync(self, payout_method: Option<PayoutType>) -> bool {
        matches!(
            (self, payout_method),
            (Self::Deutschebank, Some(PayoutType::Bank))
        )
    }
    #[cfg(feature = "payouts")]
    pub fn is_payout_quote_call_required(self) -> bool {
        matches!(self, Self::Wise | Self::Gigadat)
    }
    #[cfg(feature = "payouts")]
    pub fn supports_access_token_for_payout(self, payout_method: Option<PayoutType>) -> bool {
        matches!(
            (self, payout_method),
            (Self::Paypal, _)
                | (Self::Truelayer, _)
                | (Self::Itaubank, _)
                | (Self::Santander, Some(PayoutType::Bank))
        )
    }
    #[cfg(feature = "payouts")]
    pub fn supports_access_token_for_external_vault(self) -> bool {
        matches!(self, Self::Vgs)
    }
    #[cfg(feature = "payouts")]
    pub fn supports_vendor_disburse_account_create_for_payout(self) -> bool {
        matches!(self, Self::Stripe | Self::Nomupay)
    }
    /// Whether this FRM provider's risk API is bearer-authenticated, so a token
    /// must be fetched before the risk check. Static-key providers (nSure) and
    /// the in-process ones need none; add a provider here when it requires one.
    pub fn supports_access_token_for_frm(self) -> bool {
        false
    }
    pub fn supports_access_token(self, payment_method: PaymentMethod) -> bool {
        matches!(
            (self, payment_method),
            (Self::Airwallex, _)
                | (Self::Deutschebank, _)
                | (Self::Globalpay, _)
                | (Self::Jpmorgan, _)
                | (Self::Moneris, _)
                | (Self::Nordea, _)
                | (Self::Paypal, _)
                | (Self::Payu, _)
                | (
                    Self::Trustpay,
                    PaymentMethod::BankRedirect | PaymentMethod::BankTransfer
                )
                | (Self::Tesouro, _)
                | (Self::Iatapay, _)
                | (Self::Volt, _)
                | (Self::Itaubank, _)
                | (Self::Facilitapay, _)
                | (Self::Dwolla, _)
                | (Self::Santander, _)
                | (Self::Truelayer, _)
                | (Self::Fiservcommercehub, _)
                // The EFSTOKEN bearer for Elavon's 3DS Server.
                | (Self::Elavon, PaymentMethod::Card)
        )
    }
    pub fn requires_order_creation_before_payment(self, payment_method: PaymentMethod) -> bool {
        matches!(
            (self, payment_method),
            (Self::Razorpay, _) | (Self::Airwallex, _)
        )
    }
    pub fn supports_file_storage_module(self) -> bool {
        matches!(self, Self::Stripe | Self::Checkout | Self::Worldpayvantiv)
    }
    pub fn requires_defend_dispute(self) -> bool {
        matches!(self, Self::Adyen | Self::Checkout)
    }
    pub fn is_separate_authentication_supported(self) -> bool {
        match self {
            #[cfg(feature = "dummy_connector")]
            Self::DummyBillingConnector => false,
            #[cfg(feature = "dummy_connector")]
            Self::DummyConnector1
            | Self::DummyConnector2
            | Self::DummyConnector3
            | Self::DummyConnector4
            | Self::DummyConnector5
            | Self::DummyConnector6
            | Self::DummyConnector7 => false,
            Self::Aci
            // Add Separate authentication support for connectors
            | Self::AbsaSanlam
			| Self::Authipay
            | Self::Affirm
            | Self::Adyenplatform
            | Self::Airwallex
            | Self::Amazonpay
            | Self::Authorizedotnet
            | Self::Bambora
            | Self::Bamboraapac
            | Self::Bankofamerica
            | Self::Barclaycard
            | Self::Betterpayment
            | Self::Billwerk
            | Self::Bitpay
            | Self::Bluesnap
            | Self::Blackhawknetwork
            | Self::Calida
            | Self::Boku
            | Self::Breadpay
            | Self::Cashtocode
            | Self::Celero
            | Self::Chargebee
            | Self::Checkbook
            | Self::Coinbase
            | Self::Coingate
            | Self::Cryptopay
            | Self::Custombilling
            | Self::Cybersourcedecisionmanager
            | Self::Deutschebank
            | Self::Digitalvirgo
            | Self::Dlocal
            | Self::Dwolla
            | Self::Envoy
            | Self::Ebanx
            | Self::Elavon
            | Self::Etisalat
            | Self::ElavonPg
            | Self::Facilitapay
            | Self::Finix
            | Self::Fiserv
            | Self::Fiservemea
            | Self::Fiuu
            | Self::Flexiti
            | Self::Forte
            | Self::Getnet
            | Self::Gigadat
            | Self::Globalpay
            | Self::GlobalpaymentsRealex
            | Self::Globepay
            | Self::Gocardless
            | Self::GotymeSanlam
            | Self::Gpayments
            | Self::Hipay
            | Self::Helcim
            | Self::Hyperpg
            | Self::HyperswitchVault
            | Self::Iatapay
			| Self::Inespay
            | Self::Itaubank
            | Self::Jpmorgan
            | Self::Juspay
            | Self::Juspaythreedsserver
            | Self::Klarna
            | Self::Loonio
            | Self::Merchante
            | Self::Mifinity
            | Self::Mollie
            | Self::Moneris
            | Self::Multisafepay
            | Self::Nexinets
            | Self::Nexixpay
            | Self::Nomupay
            | Self::Nordea
            | Self::Novalnet
            | Self::Opennode
            | Self::Paybox
            | Self::Paydotcom
            | Self::Payload
            | Self::Payme
            | Self::Paynearme
            | Self::Payone
            | Self::Paypal
            | Self::Paysafe
            | Self::Paystack
            | Self::Payu
            | Self::Placetopay
            | Self::Powertranz
            | Self::Prophetpay
            | Self::Rapyd
            | Self::Recurly
            | Self::Redsys
            | Self::Revolv3
            | Self::Saferpay
            | Self::Santander
            | Self::Shift4
            | Self::Silverflow
            | Self::Square
            | Self::Stax
            | Self::Stripebilling
            | Self::Taxjar
            | Self::Interpayments
            | Self::Tesouro
            // | Self::Thunes
            | Self::Truelayer
            | Self::Trustly
            | Self::Trustpay
            | Self::Trustpayments
            // | Self::Tokenio
            | Self::Tsys
            | Self::TsysTransit
            // | Self::UnifiedAuthenticationService
            | Self::Vgs
            | Self::Volt
            | Self::Wellsfargo
            // | Self::Wellsfargopayout
            | Self::Wise
            | Self::Worldline
            | Self::Worldpay
            | Self::Worldpaymodular
            | Self::Worldpayvantiv
            | Self::Xendit
            | Self::Zen
            | Self::Zsl
            | Self::Signifyd
            | Self::Nsure
            | Self::Plaid
            | Self::Razorpay
            | Self::Riskified
            | Self::SanlamPayshield
            | Self::Threedsecureio
            | Self::Netcetera
            | Self::CtpMastercard
            | Self::Cardinal
            | Self::CtpVisa
            | Self::Noon
            | Self::Tokenex
            | Self::Tokenio
            | Self::Datatrans
            | Self::Paytm
            | Self::Payconex
            | Self::Citigate
            | Self::D24
            | Self::Worldpayraft
            | Self::Payjustnow
            | Self::Payjustnowinstore
            | Self::Phonepe
            | Self::Imerchantsolutions
            | Self::Ilixium
            | Self::Ecommpay
            | Self::JpmorganOrbital
            | Self::Payhound
            | Self::Ipay
            | Self::Givepayments => false,
            Self::Stripe | Self::Checkout | Self::Zift | Self::Nmi | Self::Braintree|
            Self::Cybersource | Self::Archipel | Self::Nuvei | Self::Adyen | Self::Fiservcommercehub | Self::Worldpayxml
            | Self::Peachpayments
            // Portico cannot authenticate: its Secure3D block only carries results computed
            // by a separate authentication connector, so external 3DS is its only 3DS mode.
            | Self::GlobalpaymentsHeartland => true,
        }
    }

    pub fn get_payment_methods_supporting_extended_authorization(self) -> HashSet<PaymentMethod> {
        HashSet::from([PaymentMethod::Card])
    }
    pub fn get_payment_method_types_supporting_extended_authorization(
        self,
    ) -> HashSet<PaymentMethodType> {
        HashSet::from([PaymentMethodType::Credit, PaymentMethodType::Debit])
    }

    pub fn is_overcapture_supported_by_connector(self) -> bool {
        matches!(self, Self::Stripe | Self::Adyen)
    }

    /// Whether an incoming webhook whose flow failed is still acknowledged to the connector.
    ///
    /// `is_resource_not_found` is `true` when the flow failed because Hyperswitch does not
    /// know the resource (payment, refund, dispute, ...) the webhook refers to.
    pub fn should_acknowledge_webhook_for_flow_error(self, is_resource_not_found: bool) -> bool {
        match self {
            // Elavon PG disables a webhook after four unacknowledged retries, so an unmatched
            // notification must still be acknowledged; the payment reconciles through sync.
            Self::Adyenplatform | Self::Adyen | Self::ElavonPg => true,
            // A Stripe account can also hold charges that were not created through
            // Hyperswitch, for example while a merchant moves its traffic in stages. Their
            // events can never be matched, and Stripe retries an unacknowledged event for up
            // to three days. Only that case is acknowledged: any other failure is still
            // returned as an error, so that Stripe retries the event.
            Self::Stripe => is_resource_not_found,
            _ => false,
        }
    }

    pub fn should_store_google_pay_pan_only_for_three_ds(
        self,
        payment_method: PaymentMethod,
        authentication_type: Option<AuthenticationType>,
        is_google_pay_transaction_pan_only: bool,
    ) -> bool {
        // Add connectors in the future as required
        matches!(self, Self::Cybersource)
            && payment_method == PaymentMethod::Wallet
            && authentication_type.is_some_and(|auth_type| auth_type.is_three_ds())
            && is_google_pay_transaction_pan_only
    }

    /// Validates if dummy connector can be created
    /// Dummy connectors can be created only if dummy_connector feature is enabled in the configs
    #[cfg(feature = "dummy_connector")]
    pub fn validate_dummy_connector_create(self, is_dummy_connector_enabled: bool) -> bool {
        matches!(
            self,
            Self::DummyConnector1
                | Self::DummyConnector2
                | Self::DummyConnector3
                | Self::DummyConnector4
                | Self::DummyConnector5
                | Self::DummyConnector6
                | Self::DummyConnector7
        ) && !is_dummy_connector_enabled
    }
}

// Enum representing different status an invoice can have.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumIter,
    strum::EnumString,
    ToSchema,
)]
#[cfg_attr(feature = "diesel", router_derive::diesel_enum(storage_type = "text"))]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum InvoiceStatus {
    InvoiceCreated,
    PaymentPending,
    PaymentPendingTimeout,
    PaymentSucceeded,
    PaymentFailed,
    PaymentCanceled,
    InvoicePaid,
    ManualReview,
    Voided,
}
