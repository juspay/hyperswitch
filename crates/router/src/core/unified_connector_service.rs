use std::{borrow::Cow, collections::HashSet, str::FromStr, time::Instant};

use actix_web::ResponseError;
use api_models::admin;
use base64::Engine;
use common_enums::{
    connector_enums::Connector, AttemptStatus, CallConnectorAction, ConnectorIntegrationType,
    ExecutionMode, ExecutionPath, GatewaySystem, PaymentMethodType, UcsAvailability,
};
use common_utils::{
    consts::BASE64_ENGINE,
    errors::{CustomResult, ErrorSwitch},
    ext_traits::{StringExt, ValueExt},
    id_type,
    request::Method,
    ucs_types,
};
use diesel_models::types::FeatureMetadata;
use error_stack::ResultExt;
use external_services::{
    grpc_client::{
        unified_connector_service::{
            ConnectorAuthMetadata, UcsConfigSource, UnifiedConnectorServiceError,
        },
        LineageIds,
    },
    superposition,
};
use hyperswitch_connectors::utils::CardData;
#[cfg(feature = "v2")]
use hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccountTypeDetails;
use hyperswitch_domain_models::{
    merchant_connector_account::ExternalVaultConnectorMetadata,
    payment_method_data as domain_pm,
    platform::Processor,
    router_data::{AccessToken, ConnectorAuthType, ErrorResponse, PaymentMethodToken, RouterData},
    router_flow_types::refunds,
    router_request_types::{RefundsData, ResponseId},
    router_response_types::{
        fraud_check::FraudCheckResponseData, AcceptDisputeResponse, DefendDisputeResponse,
        PaymentsResponseData, PayoutsResponseData, RefundsResponseData, SubmitEvidenceResponse,
    },
};
use hyperswitch_interfaces::{consts as interface_consts, helpers as interface_helpers};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use router_env::{instrument, logger, tracing};
use unified_connector_service_cards::CardNumber;
use unified_connector_service_client::payments::{
    self as payments_grpc, payment_method::PaymentMethod, CardDetails, CardDetailsWithNoCvc,
    ClassicReward, CryptoCurrency, EVoucher, PaymentServiceAuthorizeResponse,
};

use crate::{
    consts,
    core::{
        errors::{self, RouterResult},
        payments::{
            helpers::{
                get_ucs_config_source, get_ucs_enabled_mode_from_superposition,
                is_config_flag_enabled, is_googlepay_predecrypted_flow_supported,
                should_execute_based_on_rollout,
                should_execute_based_on_rollout_from_superposition,
                should_execute_based_on_rollout_with_precedence,
                should_execute_based_on_rollout_with_precedence_from_superposition,
                MerchantConnectorAccountType, ProxyOverride, RolloutExecutionResult,
                WebhookRolloutConfig, WebhookRolloutExecutionResult,
            },
            multi_currency_processing, OperationSessionGetters, OperationSessionSetters,
        },
        utils::get_flow_name,
        webhooks::types::FeatureTrackingData,
    },
    events::connector_api_logs::ConnectorEvent,
    routes::SessionState,
    types::{
        api::enums as api_enums,
        domain::Event,
        transformers::{ForeignFrom, ForeignTryFrom},
        UcsPaymentAuthorizeResponseData, UcsPaymentCaptureResponseData,
        UcsPaymentSetupRecurringResponseData, UcsRecurringPaymentChargeResponseData,
    },
};

pub mod connector_config;
pub mod frm;
pub mod kill_switch;
pub mod transformers;

#[derive(Default)]
pub struct RefundReverseUcsResponse {
    pub state_metadata: Option<common_utils::pii::SecretSerdeValue>,
    pub raw_connector_response: Option<Secret<String>>,
    pub connector_refund_id: String,
    pub status: common_enums::RefundStatus,
    pub error: Option<ErrorResponse>,
}

fn parse_grpc_enum<T>(value: i32) -> Result<T, error_stack::Report<UnifiedConnectorServiceError>>
where
    T: TryFrom<i32>,
{
    T::try_from(value).map_err(|_| {
        error_stack::Report::new(UnifiedConnectorServiceError::ResponseDeserializationFailed)
            .attach_printable(format!(
                "Invalid {} enum value: {value}",
                std::any::type_name::<T>()
            ))
    })
}

impl ForeignTryFrom<payments_grpc::PaymentMethod> for domain_pm::PaymentMethodData {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(payment_method: payments_grpc::PaymentMethod) -> Result<Self, Self::Error> {
        let payment_method = payment_method
            .payment_method
            .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?;

        match payment_method {
            PaymentMethod::Card(card) => Some(Self::Card(domain_pm::Card {
                card_number: cards::CardNumber::from_str(
                    &card
                        .card_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?
                        .get_card_no(),
                )
                .change_context(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                card_exp_month: card
                    .card_exp_month
                    .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                card_exp_year: card
                    .card_exp_year
                    .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                card_cvc: card
                    .card_cvc
                    .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                card_holder_name: card.card_holder_name,
                card_issuer: card.card_issuer,
                card_network: card
                    .card_network
                    .map(parse_grpc_enum::<payments_grpc::CardNetwork>)
                    .transpose()?
                    .map(common_enums::CardNetwork::foreign_try_from)
                    .transpose()?,
                card_type: card.card_type,
                card_issuing_country: card.card_issuing_country_alpha2,
                card_issuing_country_code: None,
                card_subtype: None,
                card_segment_type: None,
                funding_source: None,
                bank_code: card.bank_code,
                nick_name: card.nick_name.map(Secret::new),
                co_badged_card_data: None,
            })),
            PaymentMethod::CardRedirect(card_redirect) => Some(Self::CardRedirect(
                match parse_grpc_enum::<payments_grpc::card_redirect::CardRedirectType>(
                    card_redirect.r#type,
                )? {
                    payments_grpc::card_redirect::CardRedirectType::Knet => {
                        domain_pm::CardRedirectData::Knet {}
                    }
                    payments_grpc::card_redirect::CardRedirectType::Benefit => {
                        domain_pm::CardRedirectData::Benefit {}
                    }
                    payments_grpc::card_redirect::CardRedirectType::MomoAtm => {
                        domain_pm::CardRedirectData::MomoAtm {}
                    }
                    payments_grpc::card_redirect::CardRedirectType::CardRedirect => {
                        domain_pm::CardRedirectData::CardRedirect {}
                    }
                    payments_grpc::card_redirect::CardRedirectType::Unspecified
                    | payments_grpc::card_redirect::CardRedirectType::Webpay => {
                        return Err(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed.into()
                        )
                    }
                },
            )),
            PaymentMethod::UpiCollect(upi_collect) => Some(Self::Upi(
                domain_pm::UpiData::UpiCollect(domain_pm::UpiCollectData {
                    vpa_id: upi_collect
                        .vpa_id
                        .map(|vpa_id| Secret::new(vpa_id.expose())),
                    upi_source: upi_collect
                        .upi_source
                        .map(parse_grpc_enum::<payments_grpc::UpiSource>)
                        .transpose()?
                        .map(
                            <domain_pm::UpiSource as interface_helpers::ForeignFrom<
                                payments_grpc::UpiSource,
                            >>::foreign_from,
                        ),
                }),
            )),
            PaymentMethod::UpiIntent(upi_intent) => Some(Self::Upi(domain_pm::UpiData::UpiIntent(
                domain_pm::UpiIntentData {
                    app_name: upi_intent.app_name,
                    upi_source: upi_intent
                        .upi_source
                        .map(parse_grpc_enum::<payments_grpc::UpiSource>)
                        .transpose()?
                        .map(
                            <domain_pm::UpiSource as interface_helpers::ForeignFrom<
                                payments_grpc::UpiSource,
                            >>::foreign_from,
                        ),
                },
            ))),
            PaymentMethod::UpiQr(upi_qr) => {
                Some(Self::Upi(domain_pm::UpiData::UpiQr(domain_pm::UpiQrData {
                    upi_source: upi_qr
                        .upi_source
                        .map(parse_grpc_enum::<payments_grpc::UpiSource>)
                        .transpose()?
                        .map(
                            <domain_pm::UpiSource as interface_helpers::ForeignFrom<
                                payments_grpc::UpiSource,
                            >>::foreign_from,
                        ),
                })))
            }
            PaymentMethod::OpenBankingUk(open_banking_uk) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OpenBankingUk {
                    issuer: open_banking_uk
                        .issuer
                        .and_then(|issuer| common_enums::BankNames::from_str(&issuer).ok()),
                    country: open_banking_uk
                        .country
                        .and_then(|country| common_enums::CountryAlpha2::from_str(&country).ok()),
                },
            )),
            PaymentMethod::OpenBanking(open_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OpenBanking {
                    account_number: open_banking.account_number,
                    iban: open_banking.iban,
                    sort_code: open_banking.sort_code,
                    account_holder_name: open_banking.account_holder_name,
                    additional_details: open_banking
                        .additional_details
                        .and_then(|details| serde_json::from_str(details.peek()).ok())
                        .map(Secret::new),
                    bank_name: open_banking
                        .bank_name
                        .map(parse_grpc_enum::<payments_grpc::BankNames>)
                        .transpose()?
                        .map(
                            <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                                payments_grpc::BankNames,
                            >>::foreign_try_from,
                        )
                        .transpose()?,
                },
            )),
            PaymentMethod::Ideal(ideal) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Ideal {
                    bank_name: ideal
                        .bank_name
                        .map(parse_grpc_enum::<payments_grpc::BankNames>)
                        .transpose()?
                        .map(
                            <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                                payments_grpc::BankNames,
                            >>::foreign_try_from,
                        )
                        .transpose()?,
                }))
            }
            PaymentMethod::Giropay(giropay) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Giropay {
                    bank_account_bic: giropay.bank_account_bic,
                    bank_account_iban: giropay.bank_account_iban,
                    country: giropay
                        .country
                        .map(parse_grpc_enum::<payments_grpc::CountryAlpha2>)
                        .transpose()?
                        .map(common_enums::CountryAlpha2::foreign_try_from)
                        .transpose()?,
                }))
            }
            PaymentMethod::Eps(eps) => Some(Self::BankRedirect(domain_pm::BankRedirectData::Eps {
                bank_name: eps
                    .bank_name
                    .map(parse_grpc_enum::<payments_grpc::BankNames>)
                    .transpose()?
                    .map(
                        <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                            payments_grpc::BankNames,
                        >>::foreign_try_from,
                    )
                    .transpose()?,
                country: eps
                    .country
                    .map(parse_grpc_enum::<payments_grpc::CountryAlpha2>)
                    .transpose()?
                    .map(common_enums::CountryAlpha2::foreign_try_from)
                    .transpose()?,
            })),
            PaymentMethod::Sofort(sofort) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Sofort {
                    country: sofort
                        .country
                        .map(parse_grpc_enum::<payments_grpc::CountryAlpha2>)
                        .transpose()?
                        .map(common_enums::CountryAlpha2::foreign_try_from)
                        .transpose()?,
                    preferred_language: sofort.preferred_language,
                }))
            }
            PaymentMethod::Przelewy24(przelewy24) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::Przelewy24 {
                    bank_name: przelewy24
                        .bank_name
                        .map(parse_grpc_enum::<payments_grpc::BankNames>)
                        .transpose()?
                        .map(
                            <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                                payments_grpc::BankNames,
                            >>::foreign_try_from,
                        )
                        .transpose()?,
                },
            )),
            PaymentMethod::Blik(blik) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Blik {
                    blik_code: blik.blik_code,
                }))
            }
            PaymentMethod::Trustly(trustly) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Trustly {
                    country: trustly
                        .country
                        .map(parse_grpc_enum::<payments_grpc::CountryAlpha2>)
                        .transpose()?
                        .map(common_enums::CountryAlpha2::foreign_try_from)
                        .transpose()?,
                    account_holder_name: trustly.account_holder_name,
                    bank_last_digits: trustly.bank_last_digits,
                    connector_instrument_id: trustly.connector_instrument_id,
                    additional_details: trustly
                        .additional_details
                        .and_then(|details| serde_json::from_str(details.peek()).ok())
                        .map(Secret::new),
                    bank_name: trustly
                        .bank_name
                        .map(parse_grpc_enum::<payments_grpc::BankNames>)
                        .transpose()?
                        .map(
                            <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                                payments_grpc::BankNames,
                            >>::foreign_try_from,
                        )
                        .transpose()
                        .unwrap_or_else(|error| {
                            router_env::logger::warn!(
                                ?error,
                                "Failed to map Trustly bank_name returned by UCS"
                            );
                            None
                        }),
                }))
            }
            PaymentMethod::Interac(interac) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Interac {
                    country: interac
                        .country
                        .map(parse_grpc_enum::<payments_grpc::CountryAlpha2>)
                        .transpose()?
                        .map(common_enums::CountryAlpha2::foreign_try_from)
                        .transpose()?,
                    email: interac
                        .email
                        .and_then(|email| common_utils::pii::Email::try_from(email.expose()).ok()),
                }))
            }
            PaymentMethod::Bizum(_) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Bizum {}))
            }
            PaymentMethod::LocalBankRedirect(_) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::LocalBankRedirect {},
            )),
            PaymentMethod::OnlineBankingCzechRepublic(online_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OnlineBankingCzechRepublic {
                    issuer: <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                        payments_grpc::BankNames,
                    >>::foreign_try_from(parse_grpc_enum(
                        online_banking.issuer,
                    )?)?,
                },
            )),
            PaymentMethod::OnlineBankingFinland(online_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OnlineBankingFinland {
                    email: online_banking
                        .email
                        .and_then(|email| common_utils::pii::Email::try_from(email.expose()).ok()),
                },
            )),
            PaymentMethod::OnlineBankingPoland(online_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OnlineBankingPoland {
                    issuer: <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                        payments_grpc::BankNames,
                    >>::foreign_try_from(parse_grpc_enum(
                        online_banking.issuer,
                    )?)?,
                },
            )),
            PaymentMethod::OnlineBankingSlovakia(online_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OnlineBankingSlovakia {
                    issuer: <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                        payments_grpc::BankNames,
                    >>::foreign_try_from(parse_grpc_enum(
                        online_banking.issuer,
                    )?)?,
                },
            )),
            PaymentMethod::OnlineBankingThailand(online_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OnlineBankingThailand {
                    issuer: <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                        payments_grpc::BankNames,
                    >>::foreign_try_from(parse_grpc_enum(
                        online_banking.issuer,
                    )?)?,
                },
            )),
            PaymentMethod::EftBankRedirect(eft) => {
                Some(Self::BankRedirect(domain_pm::BankRedirectData::Eft {
                    provider: eft.provider,
                }))
            }
            PaymentMethod::BancontactCard(bancontact) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::BancontactCard {
                    card_number: bancontact.card_number.and_then(|card_number| {
                        cards::CardNumber::from_str(&card_number.get_card_no()).ok()
                    }),
                    card_exp_month: bancontact.card_exp_month,
                    card_exp_year: bancontact.card_exp_year,
                    card_holder_name: bancontact.card_holder_name,
                },
            )),
            PaymentMethod::OnlineBankingFpx(online_banking) => Some(Self::BankRedirect(
                domain_pm::BankRedirectData::OnlineBankingFpx {
                    issuer: <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                        payments_grpc::BankNames,
                    >>::foreign_try_from(parse_grpc_enum(
                        online_banking.issuer,
                    )?)?,
                },
            )),
            PaymentMethod::DuitNow(_) => Some(Self::RealTimePayment(Box::new(
                domain_pm::RealTimePaymentData::DuitNow {},
            ))),
            PaymentMethod::AchBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::AchBankTransfer {},
            ))),
            PaymentMethod::BacsBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::BacsBankTransfer {},
            ))),
            PaymentMethod::SepaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::SepaBankTransfer {},
            ))),
            PaymentMethod::MultibancoBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::MultibancoBankTransfer {},
            ))),
            PaymentMethod::PermataBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::PermataBankTransfer {},
            ))),
            PaymentMethod::BcaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::BcaBankTransfer {},
            ))),
            PaymentMethod::BniVaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::BniVaBankTransfer {},
            ))),
            PaymentMethod::BriVaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::BriVaBankTransfer {},
            ))),
            PaymentMethod::CimbVaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::CimbVaBankTransfer {},
            ))),
            PaymentMethod::DanamonVaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::DanamonVaBankTransfer {},
            ))),
            PaymentMethod::MandiriVaBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::MandiriVaBankTransfer {},
            ))),
            PaymentMethod::LocalBankTransfer(local_bank_transfer) => Some(Self::BankTransfer(
                Box::new(domain_pm::BankTransferData::LocalBankTransfer {
                    bank_code: local_bank_transfer.bank_code,
                }),
            )),
            PaymentMethod::IndonesianBankTransfer(indonesian_bank_transfer) => {
                Some(Self::BankTransfer(Box::new(
                    domain_pm::BankTransferData::IndonesianBankTransfer {
                        bank_name: indonesian_bank_transfer
                            .bank_name
                            .map(parse_grpc_enum::<payments_grpc::BankNames>)
                            .transpose()?
                            .map(
                                <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                                    payments_grpc::BankNames,
                                >>::foreign_try_from,
                            )
                            .transpose()?,
                    },
                )))
            }
            PaymentMethod::Pse(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::Pse {},
            ))),
            PaymentMethod::InstantBankTransfer(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::InstantBankTransfer {},
            ))),
            PaymentMethod::InstantBankTransferFinland(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::InstantBankTransferFinland {},
            ))),
            PaymentMethod::InstantBankTransferPoland(_) => Some(Self::BankTransfer(Box::new(
                domain_pm::BankTransferData::InstantBankTransferPoland {},
            ))),
            PaymentMethod::Klarna(_) => {
                Some(Self::PayLater(domain_pm::PayLaterData::KlarnaRedirect {}))
            }
            PaymentMethod::Affirm(_) => {
                Some(Self::PayLater(domain_pm::PayLaterData::AffirmRedirect {}))
            }
            PaymentMethod::AfterpayClearpay(_) => Some(Self::PayLater(
                domain_pm::PayLaterData::AfterpayClearpayRedirect {},
            )),
            PaymentMethod::Alma(_) => {
                Some(Self::PayLater(domain_pm::PayLaterData::AlmaRedirect {}))
            }
            PaymentMethod::ClassicReward(_) | PaymentMethod::EVoucher(_) => Some(Self::Reward),
            PaymentMethod::PaypalSdk(paypal_sdk) => Some(Self::Wallet(
                domain_pm::WalletData::PaypalSdk(domain_pm::PayPalWalletData {
                    token: paypal_sdk
                        .token
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?
                        .expose(),
                }),
            )),
            PaymentMethod::ApplePayThirdPartySdk(apple_pay) => {
                Some(Self::Wallet(domain_pm::WalletData::ApplePayThirdPartySdk(
                    Box::new(domain_pm::ApplePayThirdPartySdkData {
                        token: apple_pay.token,
                    }),
                )))
            }
            PaymentMethod::GooglePayThirdPartySdk(google_pay) => {
                Some(Self::Wallet(domain_pm::WalletData::GooglePayThirdPartySdk(
                    Box::new(domain_pm::GooglePayThirdPartySdkData {
                        token: google_pay.token,
                    }),
                )))
            }
            PaymentMethod::BluecodeRedirect(_) => {
                Some(Self::Wallet(domain_pm::WalletData::BluecodeRedirect {}))
            }
            PaymentMethod::PaypalRedirect(paypal_redirect) => Some(Self::Wallet(
                domain_pm::WalletData::PaypalRedirect(domain_pm::PaypalRedirection {
                    email: paypal_redirect
                        .email
                        .and_then(|email| common_utils::pii::Email::try_from(email.expose()).ok()),
                    payer_id: None,
                }),
            )),
            PaymentMethod::Crypto(crypto) => Some(Self::Crypto(domain_pm::CryptoData {
                pay_currency: crypto.pay_currency,
                network: crypto.network,
            })),
            PaymentMethod::Ach(ach) => {
                Some(Self::BankDebit(domain_pm::BankDebitData::AchBankDebit {
                    account_number: ach
                        .account_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    routing_number: ach
                        .routing_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    bank_account_holder_name: ach.bank_account_holder_name,
                    bank_name: Some(
                        <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                            payments_grpc::BankNames,
                        >>::foreign_try_from(parse_grpc_enum(
                            ach.bank_name,
                        )?)?,
                    ),
                    bank_type: Some(
                        <common_enums::BankType as interface_helpers::ForeignTryFrom<
                            payments_grpc::BankType,
                        >>::foreign_try_from(parse_grpc_enum(
                            ach.bank_type,
                        )?)?,
                    ),
                    bank_holder_type: Some(
                        <common_enums::BankHolderType as interface_helpers::ForeignTryFrom<
                            payments_grpc::BankHolderType,
                        >>::foreign_try_from(parse_grpc_enum(
                            ach.bank_holder_type,
                        )?)?,
                    ),
                }))
            }
            PaymentMethod::Sepa(sepa) => {
                Some(Self::BankDebit(domain_pm::BankDebitData::SepaBankDebit {
                    iban: sepa
                        .iban
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    bank_account_holder_name: sepa.bank_account_holder_name,
                }))
            }
            PaymentMethod::Becs(becs) => {
                Some(Self::BankDebit(domain_pm::BankDebitData::BecsBankDebit {
                    account_number: becs
                        .account_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    bsb_number: becs
                        .bsb_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    bank_account_holder_name: becs.bank_account_holder_name,
                }))
            }
            PaymentMethod::Bacs(bacs) => {
                Some(Self::BankDebit(domain_pm::BankDebitData::BacsBankDebit {
                    account_number: bacs
                        .account_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    sort_code: bacs
                        .sort_code
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    bank_account_holder_name: bacs.bank_account_holder_name,
                }))
            }
            PaymentMethod::SepaGuaranteedDebit(sepa) => Some(Self::BankDebit(
                domain_pm::BankDebitData::SepaGuarenteedBankDebit {
                    iban: sepa
                        .iban
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    bank_account_holder_name: sepa.bank_account_holder_name,
                },
            )),
            PaymentMethod::Eft(eft) => {
                Some(Self::BankDebit(domain_pm::BankDebitData::EftDebitOrder {
                    account_number: eft
                        .account_number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    branch_code: eft.branch_code,
                    bank_account_holder_name: eft.bank_account_holder_name,
                    bank_name: Some(
                        <common_enums::BankNames as interface_helpers::ForeignTryFrom<
                            payments_grpc::BankNames,
                        >>::foreign_try_from(parse_grpc_enum(
                            eft.bank_name,
                        )?)?,
                    ),
                    bank_type: Some(
                        <common_enums::BankType as interface_helpers::ForeignTryFrom<
                            payments_grpc::BankType,
                        >>::foreign_try_from(parse_grpc_enum(
                            eft.bank_type,
                        )?)?,
                    ),
                }))
            }
            PaymentMethod::Boleto(boleto) => Some(Self::Voucher(domain_pm::VoucherData::Boleto(
                Box::new(domain_pm::BoletoVoucherData {
                    social_security_number: boleto.social_security_number.map(Secret::new),
                    bank_number: None,
                    document_type: None,
                    fine_percentage: None,
                    fine_quantity_days: None,
                    interest_percentage: None,
                    write_off_quantity_days: None,
                    messages: None,
                    due_date: boleto.expiration_date,
                }),
            ))),
            PaymentMethod::Alfamart(_) => Some(Self::Voucher(domain_pm::VoucherData::Alfamart(
                Box::new(domain_pm::AlfamartVoucherData {}),
            ))),
            PaymentMethod::Indomaret(_) => Some(Self::Voucher(domain_pm::VoucherData::Indomaret(
                Box::new(domain_pm::IndomaretVoucherData {}),
            ))),
            PaymentMethod::Oxxo(_) => Some(Self::Voucher(domain_pm::VoucherData::Oxxo)),
            PaymentMethod::SevenEleven(_) => Some(Self::Voucher(
                domain_pm::VoucherData::SevenEleven(Box::new(domain_pm::JCSVoucherData {})),
            )),
            PaymentMethod::Lawson(_) => Some(Self::Voucher(domain_pm::VoucherData::Lawson(
                Box::new(domain_pm::JCSVoucherData {}),
            ))),
            PaymentMethod::MiniStop(_) => Some(Self::Voucher(domain_pm::VoucherData::MiniStop(
                Box::new(domain_pm::JCSVoucherData {}),
            ))),
            PaymentMethod::FamilyMart(_) => Some(Self::Voucher(
                domain_pm::VoucherData::FamilyMart(Box::new(domain_pm::JCSVoucherData {})),
            )),
            PaymentMethod::Seicomart(_) => Some(Self::Voucher(domain_pm::VoucherData::Seicomart(
                Box::new(domain_pm::JCSVoucherData {}),
            ))),
            PaymentMethod::PayEasy(_) => Some(Self::Voucher(domain_pm::VoucherData::PayEasy(
                Box::new(domain_pm::JCSVoucherData {}),
            ))),
            PaymentMethod::Givex(givex) => Some(Self::GiftCard(Box::new(
                domain_pm::GiftCardData::Givex(domain_pm::GiftCardDetails {
                    number: givex
                        .number
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                    cvc: givex
                        .cvc
                        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?,
                }),
            ))),
            PaymentMethod::PaySafeCard(_) => Some(Self::GiftCard(Box::new(
                domain_pm::GiftCardData::PaySafeCard {},
            ))),
            PaymentMethod::OpenBankingPis(_) => Some(Self::OpenBanking(
                domain_pm::OpenBankingData::OpenBankingPIS {},
            )),
            _ => None,
        }
        .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed.into())
    }
}

/// Returns Apple Pay data from payment method token when it has decrypt data,
/// otherwise returns the original payment data.
fn get_apple_pay_payment_data(
    payment_data: &common_types::payments::ApplePayPaymentData,
    payment_method_token: Option<&PaymentMethodToken>,
) -> common_types::payments::ApplePayPaymentData {
    match (payment_data, payment_method_token) {
        (
            common_types::payments::ApplePayPaymentData::Encrypted(_),
            Some(PaymentMethodToken::ApplePayDecrypt(apple_pay_decrypt_data)),
        ) => common_types::payments::ApplePayPaymentData::Decrypted(
            apple_pay_decrypt_data.as_ref().clone(),
        ),
        // Fallback: keep original payload for non-matching token cases.
        _ => payment_data.clone(),
    }
}

fn get_google_pay_tokenization_data(
    tokenization_data: &common_types::payments::GpayTokenizationData,
    payment_method_token: Option<&PaymentMethodToken>,
    connector_meta_data: Option<&common_utils::pii::SecretSerdeValue>,
) -> common_types::payments::GpayTokenizationData {
    if !is_googlepay_predecrypted_flow_supported(connector_meta_data.cloned()) {
        return tokenization_data.clone();
    }
    match (tokenization_data, payment_method_token) {
        (
            common_types::payments::GpayTokenizationData::Encrypted(_),
            Some(PaymentMethodToken::GooglePayDecrypt(google_pay_decrypt_data)),
        ) => common_types::payments::GpayTokenizationData::Decrypted(
            google_pay_decrypt_data.as_ref().clone(),
        ),
        // Fallback: keep original payload for non-matching token cases.
        _ => tokenization_data.clone(),
    }
}

/// Returns Paze data from payment method token when it has decrypt data,
/// otherwise returns data from wallet payload.
fn get_paze_wallet_data(
    wallet_data: &hyperswitch_domain_models::payment_method_data::PazeWalletData,
    payment_method_token: Option<&PaymentMethodToken>,
) -> CustomResult<payments_grpc::paze_wallet::PazeData, UnifiedConnectorServiceError> {
    match payment_method_token {
        Some(PaymentMethodToken::PazeDecrypt(paze_decrypted_data)) => {
            Ok(payments_grpc::paze_wallet::PazeData::DecryptedData(
                payments_grpc::PazeDecryptedData::foreign_try_from(paze_decrypted_data.as_ref())?,
            ))
        }
        _ => payments_grpc::paze_wallet::PazeData::foreign_try_from(wallet_data),
    }
}

pub async fn get_access_token_from_ucs_response(
    session_state: &SessionState,
    processor: &Processor,
    connector_name: &str,
    merchant_connector_id: Option<&id_type::MerchantConnectorAccountId>,
    creds_identifier: Option<String>,
    ucs_state: Option<&unified_connector_service_client::payments::ConnectorState>,
) -> CustomResult<Option<AccessToken>, UnifiedConnectorServiceError> {
    let ucs_access_token = ucs_state
        .and_then(|state| state.access_token.as_ref())
        .map(AccessToken::foreign_try_from)
        .transpose()
        .inspect_err(|err| {
            logger::warn!(
                error = ?err,
                "Invalid access token received from UCS connector state"
            )
        })?;

    let merchant_id = processor.get_account().get_id();

    let merchant_connector_id_or_connector_name = merchant_connector_id
        .map(|mca_id| mca_id.get_string_repr().to_string())
        .or(creds_identifier.map(|id| id.to_string()))
        .unwrap_or(connector_name.to_string());

    let key = common_utils::access_token::get_default_access_token_key(
        merchant_id,
        merchant_connector_id_or_connector_name,
    );

    if let Ok(Some(cached_token)) = session_state.store.get_access_token(key).await {
        if let Some(ref ucs_token) = ucs_access_token {
            if cached_token.token.peek() == ucs_token.token.peek() {
                return Ok(None);
            }
        }
    }

    Ok(ucs_access_token)
}

pub async fn set_access_token_for_ucs(
    state: &SessionState,
    processor: &Processor,
    connector_name: &str,
    access_token: AccessToken,
    merchant_connector_id: Option<&id_type::MerchantConnectorAccountId>,
    creds_identifier: Option<String>,
) -> Result<(), errors::StorageError> {
    let merchant_id = processor.get_account().get_id();

    let merchant_connector_id_or_connector_name = merchant_connector_id
        .map(|mca_id| mca_id.get_string_repr().to_string())
        .or(creds_identifier.map(|id| id.to_string()))
        .unwrap_or(connector_name.to_string());

    let key = common_utils::access_token::get_default_access_token_key(
        merchant_id,
        &merchant_connector_id_or_connector_name,
    );

    let modified_access_token = AccessToken {
        expires: access_token
            .expires
            .saturating_sub(consts::REDUCE_ACCESS_TOKEN_EXPIRY_TIME.into()),
        ..access_token
    };

    logger::debug!(
        access_token_expiry_after_modification = modified_access_token.expires,
        merchant_id = ?merchant_id,
        connector_name = connector_name,
        merchant_connector_id_or_connector_name = merchant_connector_id_or_connector_name
    );

    if let Err(access_token_set_error) = state
        .store
        .set_access_token(key, modified_access_token)
        .await
    {
        // If we are not able to set the access token in redis, the error should just be logged and proceed with the payment
        // Payments should not fail, once the access token is successfully created
        // The next request will create new access token, if required
        logger::error!(access_token_set_error=?access_token_set_error, "Failed to store UCS access token");
    }

    Ok(())
}

/// Type alias for return type used by unified connector service response handlers
type UnifiedConnectorServiceResult = CustomResult<
    (
        Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>,
        u16,
    ),
    UnifiedConnectorServiceError,
>;

/// Type alias for return type used by unified connector service refund response handlers
type UnifiedConnectorServiceRefundResult =
    CustomResult<(Result<RefundsResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>;

type UnifiedConnectorServiceRefundVoidPostRefundResult = CustomResult<
    (
        RefundReverseUcsResponse,
        Result<RefundsResponseData, ErrorResponse>,
        u16,
    ),
    UnifiedConnectorServiceError,
>;

type UnifiedConnectorServiceCreateOrderResult = CustomResult<
    (
        Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>,
        u16,
    ),
    UnifiedConnectorServiceError,
>;

/// Checks if the Unified Connector Service (UCS) is available for use.
/// Reads from DB only (original behavior).
pub(crate) async fn check_ucs_availability(state: &SessionState) -> UcsAvailability {
    let request_id = state
        .request_id
        .as_ref()
        .map(|r| r.to_string())
        .unwrap_or_default();
    let is_client_available = state.grpc_client.unified_connector_service_client.is_some();

    let is_enabled = is_config_flag_enabled(state, consts::UCS_ENABLED).await;

    match (is_client_available, is_enabled) {
        (true, true) => {
            router_env::logger::debug!(request_id = %request_id, "UCS is available and enabled");
            UcsAvailability::Enabled
        }
        _ => {
            router_env::logger::debug!(
                request_id = %request_id,
                "UCS client is {} and UCS is {} in configuration",
                if is_client_available {
                    "available"
                } else {
                    "not available"
                },
                if is_enabled { "enabled" } else { "not enabled" }
            );
            UcsAvailability::Disabled
        }
    }
}

/// Checks UCS availability reading purely from Superposition (no DB fallback).
/// Supports three-value UcsAvailability: Enabled, Disabled, ShadowDisabled.
async fn check_ucs_availability_from_superposition(state: &SessionState) -> UcsAvailability {
    let request_id = state
        .request_id
        .as_ref()
        .map(|r| r.to_string())
        .unwrap_or_default();
    let is_client_available = state.grpc_client.unified_connector_service_client.is_some();

    let ucs_mode = get_ucs_enabled_mode_from_superposition(state).await;

    match (is_client_available, &ucs_mode) {
        (true, UcsAvailability::Enabled) => {
            router_env::logger::debug!(request_id = %request_id, "UCS is available and enabled");
            UcsAvailability::Enabled
        }
        (true, UcsAvailability::ShadowDisabled) => {
            router_env::logger::debug!(request_id = %request_id, "UCS is available but shadow is disabled");
            UcsAvailability::ShadowDisabled
        }
        _ => {
            router_env::logger::debug!(
                request_id = %request_id,
                "UCS client is {} and UCS mode is {:?} in configuration",
                if is_client_available {
                    "available"
                } else {
                    "not available"
                },
                ucs_mode
            );
            UcsAvailability::Disabled
        }
    }
}

/// Determines the connector integration type based on UCS configuration or on both
pub async fn determine_connector_integration_type(
    state: &SessionState,
    connector: Connector,
) -> RouterResult<ConnectorIntegrationType> {
    let request_id = state
        .request_id
        .as_ref()
        .map(|r| r.to_string())
        .unwrap_or_default();
    match state.conf.grpc_client.unified_connector_service.as_ref() {
        Some(ucs_config) => {
            let is_ucs_only = is_ucs_only_connector(&ucs_config.ucs_only_connectors, connector);

            if is_ucs_only {
                router_env::logger::debug!(
                    request_id = %request_id,
                    connector = ?connector,
                    ucs_only_list = is_ucs_only,
                    "Using UcsConnector"
                );
                Ok(ConnectorIntegrationType::UcsConnector)
            } else {
                router_env::logger::debug!(
                    request_id = %request_id,
                    connector = ?connector,
                    "Using DirectandUCSConnector - not in ucs_only_list"
                );
                Ok(ConnectorIntegrationType::DirectandUCSConnector)
            }
        }
        None => {
            router_env::logger::debug!(
                request_id = %request_id,
                connector = ?connector,
                "UCS config not present, using DirectandUCSConnector"
            );
            Ok(ConnectorIntegrationType::DirectandUCSConnector)
        }
    }
}

const INLINE_UCS_ONLY_CONNECTORS: &[Connector] = &[
    Connector::Imerchantsolutions,
    Connector::Paytm,
    Connector::Phonepe,
    Connector::Hyperpg,
    Connector::Revolv3,
    Connector::Fiservcommercehub,
    Connector::AbsaSanlam,
    Connector::Interpayments,
    Connector::Payconex,
    Connector::Dlocal,
    Connector::Barclaycard,
    Connector::TsysTransit,
    Connector::Jpmorgan,
    Connector::Datatrans,
    Connector::Givepayments,
    Connector::Tesouro,
    Connector::Citigate,
    Connector::Ilixium,
    Connector::Moneris,
    Connector::Elavon,
    Connector::Worldpayraft,
];

fn is_ucs_only_connector(configured_connectors: &HashSet<Connector>, connector: Connector) -> bool {
    INLINE_UCS_ONLY_CONNECTORS.contains(&connector) || configured_connectors.contains(&connector)
}

/// Routes UCS execution using the configured UCS config source.
pub async fn should_call_unified_connector_service<F: Clone, T, R>(
    state: &SessionState,
    processor: &Processor,
    router_data: &RouterData<F, T, R>,
    previous_gateway: Option<GatewaySystem>,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    transaction_type: common_enums::TransactionType,
) -> RouterResult<(ExecutionPath, SessionState, RolloutExecutionResult)>
where
    R: Send + Sync + Clone,
{
    let config_source = get_ucs_config_source(state);

    match config_source {
        UcsConfigSource::Superposition => {
            Box::pin(should_call_ucs_via_superposition(
                state,
                processor,
                router_data,
                previous_gateway,
                call_connector_action,
                shadow_ucs_call_connector_action,
                transaction_type,
            ))
            .await
        }
        UcsConfigSource::Database => {
            Box::pin(should_call_ucs_via_db(
                state,
                processor,
                router_data,
                previous_gateway,
                call_connector_action,
                shadow_ucs_call_connector_action,
                transaction_type,
            ))
            .await
        }
    }
}

/// Legacy DB-based implementation: reads UCS config from the configs database table.
/// No superposition involved.
async fn should_call_ucs_via_db<F: Clone, T, R>(
    state: &SessionState,
    processor: &Processor,
    router_data: &RouterData<F, T, R>,
    previous_gateway: Option<GatewaySystem>,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    transaction_type: common_enums::TransactionType,
) -> RouterResult<(ExecutionPath, SessionState, RolloutExecutionResult)>
where
    R: Send + Sync + Clone,
{
    // Extract context information
    let merchant_id = processor.get_account().get_id().get_string_repr();
    let org_id = processor.get_account().get_org_id().get_string_repr();
    let request_id = state
        .request_id
        .as_ref()
        .map(|r| r.to_string())
        .unwrap_or_default();

    let connector_name = &router_data.connector;
    let connector_enum = parse_connector_name(connector_name)?;

    let flow_name = get_flow_name::<F>()?;

    // Check UCS availability using idiomatic helper
    let ucs_availability = check_ucs_availability(state).await;

    // Build rollout keys in ascending precedence order.
    // Payments use org-level hierarchy; payouts use a single merchant-level key for now.
    let (rollout_keys, _) = build_rollout_context_for_transaction(
        transaction_type,
        org_id,
        merchant_id,
        connector_name,
        &flow_name,
        router_data,
    );

    // Determine connector integration type
    let connector_integration_type =
        determine_connector_integration_type(state, connector_enum).await?;

    // Try keys highest → lowest precedence, use first match found
    let mut rollout_result =
        should_execute_based_on_rollout_with_precedence(state, &rollout_keys).await?;

    let (gateway_system, execution_path, session_state) = resolve_ucs_execution_decision(
        state,
        merchant_id,
        connector_name,
        &flow_name,
        previous_gateway,
        call_connector_action,
        shadow_ucs_call_connector_action,
        ucs_availability,
        &mut rollout_result,
        connector_integration_type,
        router_data.payment_method,
        router_data.payment_method_type,
        &router_data.payment_id,
    )
    .await?;

    router_env::logger::info!(
        request_id = %request_id,
        "Payment gateway decision: gateway={:?}, execution_path={:?} - merchant_id={}, connector={}, flow={}",
        gateway_system,
        execution_path,
        merchant_id,
        connector_name,
        flow_name
    );

    Ok((execution_path, session_state, rollout_result))
}

/// Superposition-based implementation: reads all UCS config purely from Superposition
/// with dimensional context. No DB fallback.
async fn should_call_ucs_via_superposition<F: Clone, T, R>(
    state: &SessionState,
    processor: &Processor,
    router_data: &RouterData<F, T, R>,
    previous_gateway: Option<GatewaySystem>,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    transaction_type: common_enums::TransactionType,
) -> RouterResult<(ExecutionPath, SessionState, RolloutExecutionResult)>
where
    R: Send + Sync + Clone,
{
    let merchant_id = processor.get_account().get_id().get_string_repr();
    let org_id = processor.get_account().get_org_id().get_string_repr();
    let request_id = state
        .request_id
        .as_ref()
        .map(|r| r.to_string())
        .unwrap_or_default();

    let connector_name = &router_data.connector;
    let connector_enum = parse_connector_name(connector_name)?;

    let flow_name = get_flow_name::<F>()?;

    let ucs_availability = check_ucs_availability_from_superposition(state).await;

    let (rollout_keys, superposition_context) = build_rollout_context_for_transaction(
        transaction_type,
        org_id,
        merchant_id,
        connector_name,
        &flow_name,
        router_data,
    );

    let connector_integration_type =
        determine_connector_integration_type(state, connector_enum).await?;

    let mut rollout_result = should_execute_based_on_rollout_with_precedence_from_superposition(
        state,
        consts::superposition::UCS_ROLLOUT_CONFIG,
        Some(superposition_context),
    )
    .await?;

    let (gateway_system, execution_path, session_state) = resolve_ucs_execution_decision(
        state,
        merchant_id,
        connector_name,
        &flow_name,
        previous_gateway,
        call_connector_action,
        shadow_ucs_call_connector_action,
        ucs_availability,
        &mut rollout_result,
        connector_integration_type,
        router_data.payment_method,
        router_data.payment_method_type,
        &router_data.payment_id,
    )
    .await?;

    router_env::logger::info!(
        request_id = %request_id,
        "Payment gateway decision (Superposition): gateway={:?}, execution_path={:?} - merchant_id={}, connector={}, flow={}, rollout_keys={:?}",
        gateway_system,
        execution_path,
        merchant_id,
        connector_name,
        flow_name,
        rollout_keys
    );

    Ok((execution_path, session_state, rollout_result))
}

/// Parses a connector name string into the Connector enum.
fn parse_connector_name(connector_name: &str) -> RouterResult<Connector> {
    Connector::from_str(connector_name)
        .change_context(errors::ApiErrorResponse::IncorrectConnectorNameGiven)
        .attach_printable_lazy(|| format!("Failed to parse connector name: {connector_name}"))
}

/// Builds rollout keys and superposition context based on the transaction type.
fn build_rollout_context_for_transaction<F: Clone, T, R>(
    transaction_type: common_enums::TransactionType,
    org_id: &str,
    merchant_id: &str,
    connector_name: &str,
    flow_name: &str,
    router_data: &RouterData<F, T, R>,
) -> (Vec<String>, superposition::ConfigContext) {
    match transaction_type {
        common_enums::TransactionType::Payment
        | common_enums::TransactionType::ThreeDsAuthentication => build_rollout_keys_and_context(
            org_id,
            merchant_id,
            connector_name,
            flow_name,
            router_data.payment_method,
            router_data.payment_method_type,
        ),
        common_enums::TransactionType::Payout => build_rollout_keys_and_context_for_payouts(
            merchant_id,
            connector_name,
            flow_name,
            router_data.payment_method_type,
        ),
    }
}

/// Resolves the shared execution path + session state for UCS routing.
#[allow(clippy::too_many_arguments)]
async fn resolve_ucs_execution_decision(
    state: &SessionState,
    merchant_id: &str,
    connector_name: &str,
    flow_name: &str,
    previous_gateway: Option<GatewaySystem>,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    ucs_availability: UcsAvailability,
    rollout_result: &mut RolloutExecutionResult,
    connector_integration_type: ConnectorIntegrationType,
    payment_method: common_enums::PaymentMethod,
    payment_method_type: Option<PaymentMethodType>,
    payment_id: &str,
) -> RouterResult<(GatewaySystem, ExecutionPath, SessionState)> {
    let request_id = state
        .request_id
        .as_ref()
        .map(|r| r.to_string())
        .unwrap_or_default();
    let (mut gateway_system, mut execution_path) = if ucs_availability == UcsAvailability::Disabled
    {
        match call_connector_action {
            CallConnectorAction::UCSConsumeResponse(_) => {
                Err(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("CallConnectorAction UCSConsumeResponse received but UCS is disabled. This action is only valid in UCS gateway")?
            }
            CallConnectorAction::Avoid
            | CallConnectorAction::Trigger
            | CallConnectorAction::HandleResponse { .. }
            | CallConnectorAction::HandleResponseWithoutBuildRequest
            | CallConnectorAction::StatusUpdate { .. } => {
                router_env::logger::debug!(request_id = %request_id, "UCS is disabled, using Direct gateway");
                (GatewaySystem::Direct, ExecutionPath::Direct)
            }
        }
    } else {
        match call_connector_action {
            CallConnectorAction::UCSConsumeResponse(_) => {
                router_env::logger::info!(
                    request_id = %request_id,
                    "CallConnectorAction UCSConsumeResponse received, using UCS gateway"
                );
                (
                    GatewaySystem::UnifiedConnectorService,
                    ExecutionPath::UnifiedConnectorService,
                )
            }
            CallConnectorAction::HandleResponse { .. } => {
                router_env::logger::info!(
                    request_id = %request_id,
                    "CallConnectorAction HandleResponse received, using Direct gateway"
                );
                if shadow_ucs_call_connector_action.is_some() {
                    (
                        GatewaySystem::Direct,
                        ExecutionPath::ShadowUnifiedConnectorService,
                    )
                } else {
                    (GatewaySystem::Direct, ExecutionPath::Direct)
                }
            }
            CallConnectorAction::Trigger
            | CallConnectorAction::HandleResponseWithoutBuildRequest
            | CallConnectorAction::Avoid
            | CallConnectorAction::StatusUpdate { .. } => {
                let execution_mode = rollout_execution_mode(rollout_result);
                let execution_mode = resolve_execution_mode(execution_mode, ucs_availability);
                decide_execution_path(connector_integration_type, previous_gateway, execution_mode)?
            }
        }
    };

    if matches!(execution_path, ExecutionPath::UnifiedConnectorService)
        && is_kill_switch_applicable(connector_integration_type, &call_connector_action)
    {
        let rollout_scope = build_merchant_rollout_scope(
            merchant_id,
            connector_name,
            flow_name,
            payment_method,
            payment_method_type,
        );

        // This is the scope the decision is made under. Every connector call the decision
        // authorises counts against it, including the flows that inherit it without gating
        // for themselves.
        rollout_result.rollout_scope = Some(rollout_scope.clone());

        if Box::pin(kill_switch::is_kill_switched(
            state,
            &rollout_scope,
            rollout_result.rollout_settings(),
        ))
        .await
        {
            // Same dimensions as UCS_KILL_SWITCH_COUNTER_INCREMENTED so one alert can
            // correlate "counter rose" with "traffic actually diverted".
            router_env::logger::warn!(
                rollout_scope = %rollout_scope,
                merchant_id = %merchant_id,
                connector = %connector_name,
                flow = %flow_name,
                payment_method = ?payment_method,
                payment_method_type = ?payment_method_type,
                kill_switch_enabled = rollout_result.kill_switch_enabled,
                threshold = rollout_result.kill_switch_threshold,
                connector_decline_threshold = ?rollout_result.connector_decline_threshold,
                request_id = ?state.request_id,
                "UCS_KILL_SWITCH_DIVERTED_TO_DIRECT"
            );
            // A safety fallback must not depend on the comparison service or MITM proxy.
            // Shadow traffic is an explicit rollout choice, not a kill-switch fallback.
            gateway_system = GatewaySystem::Direct;
            execution_path = ExecutionPath::Direct;
        }
    }

    // Apply both manual and automatic shadow stops before any proxy override.
    if matches!(execution_path, ExecutionPath::ShadowUnifiedConnectorService)
        && kill_switch::shadow::should_stop(state, ucs_availability).await
    {
        gateway_system = GatewaySystem::Direct;
        execution_path = ExecutionPath::Direct;
        router_env::logger::warn!(
            payment_id = %payment_id,
            merchant_id = %merchant_id,
            key = consts::UCS_SHADOW_KILL_SWITCH_REDIS_KEY,
            "Shadow stopped by availability or kill switch; routing to Direct without proxy override"
        );
    }

    // Handle proxy configuration for Shadow UCS flows
    let session_state = match execution_path {
        ExecutionPath::ShadowUnifiedConnectorService => {
            // For shadow UCS, use rollout_result for proxy configuration since it takes priority
            match &rollout_result.proxy_override {
                Some(proxy_override) => {
                    router_env::logger::debug!(
                        request_id = %request_id,
                        proxy_override = ?proxy_override,
                        "Creating updated session state with proxy configuration for Shadow UCS"
                    );
                    create_updated_session_state_with_proxy(state.clone(), proxy_override)
                }
                None => {
                    // info, not debug: this downgrade has to be visible at default log levels.
                    router_env::logger::info!(
                        request_id = %request_id,
                        "No proxy override available for Shadow UCS; falling back to Direct, so no shadow comparison will run for this request"
                    );
                    execution_path = ExecutionPath::Direct;
                    state.clone()
                }
            }
        }
        ExecutionPath::Direct | ExecutionPath::UnifiedConnectorService => state.clone(),
    };

    Ok((gateway_system, execution_path, session_state))
}

/// Creates a new SessionState with proxy configuration updated from the override
fn create_updated_session_state_with_proxy(
    state: SessionState,
    proxy_override: &ProxyOverride,
) -> SessionState {
    let mut updated_state = state;

    // Create updated configuration with proxy overrides
    let mut updated_conf = (*updated_state.conf).clone();

    // Update proxy URLs with overrides, falling back to existing values
    if let Some(ref http_url) = proxy_override.http_url {
        updated_conf.proxy.http_url = Some(http_url.clone());
    }
    if let Some(ref https_url) = proxy_override.https_url {
        updated_conf.proxy.https_url = Some(https_url.clone());
    }

    updated_state.conf = std::sync::Arc::new(updated_conf);

    updated_state
}

/// Resolves the effective execution mode by applying the shadow disabled switch.
/// If the resolved mode is Shadow and ucs_enabled is "shadow_disabled",
/// falls back to NotApplicable (Direct path).
fn resolve_execution_mode(
    execution_mode: ExecutionMode,
    ucs_availability: UcsAvailability,
) -> ExecutionMode {
    if execution_mode == ExecutionMode::Shadow
        && ucs_availability == UcsAvailability::ShadowDisabled
    {
        router_env::logger::info!("UCS shadow is disabled, falling back to Direct");
        ExecutionMode::NotApplicable
    } else {
        execution_mode
    }
}

// Only explicitly sampled shadow traffic may depend on the comparison proxy.
fn rollout_execution_mode(rollout_result: &RolloutExecutionResult) -> ExecutionMode {
    if rollout_result.should_execute {
        rollout_result.execution_mode
    } else {
        ExecutionMode::NotApplicable
    }
}

/// Whether the kill switch may divert this call away from UCS.
///
/// Two cases have nothing to fall back to, so diverting them would not protect the merchant — it
/// would be the outage:
///
/// - [`ConnectorIntegrationType::UcsConnector`] connectors are served only by UCS. There are live
///   merchants on these today, and the direct implementations behind them have never taken
///   production traffic.
/// - [`CallConnectorAction::UCSConsumeResponse`] carries a response UCS has already produced;
///   handing it to any other gateway errors out, as the `UcsAvailability::Disabled` arm shows.
fn is_kill_switch_applicable(
    connector_integration_type: ConnectorIntegrationType,
    call_connector_action: &CallConnectorAction,
) -> bool {
    !matches!(
        connector_integration_type,
        ConnectorIntegrationType::UcsConnector
    ) && !matches!(
        call_connector_action,
        CallConnectorAction::UCSConsumeResponse(_)
    )
}

/// Whether an external vault proxy authorize for `connector_name` would reach the connector over
/// UCS.
///
/// `decide_execution_path` pins a later attempt to the gateway the earlier one used, and the
/// external vault proxy has no Direct implementation. A fallback that would land on Direct cannot
/// authorize, so the caller checks this before creating an attempt for it.
#[cfg(feature = "v1")]
pub async fn is_ucs_execution_path_for_external_vault_proxy(
    state: &SessionState,
    processor: &Processor,
    connector_name: &str,
    payment_method: common_enums::PaymentMethod,
    payment_method_type: Option<PaymentMethodType>,
) -> RouterResult<bool> {
    let connector_enum = Connector::from_str(connector_name)
        .change_context(errors::ApiErrorResponse::IncorrectConnectorNameGiven)
        .attach_printable_lazy(|| format!("Failed to parse connector name: {connector_name}"))?;

    let config_source = get_ucs_config_source(state);
    let ucs_availability = match config_source {
        UcsConfigSource::Database => check_ucs_availability(state).await,
        UcsConfigSource::Superposition => check_ucs_availability_from_superposition(state).await,
    };

    match ucs_availability {
        UcsAvailability::Disabled => Ok(false),
        UcsAvailability::Enabled | UcsAvailability::ShadowDisabled => {
            let (rollout_keys, superposition_context) = build_rollout_keys_and_context(
                processor.get_account().get_org_id().get_string_repr(),
                processor.get_account().get_id().get_string_repr(),
                connector_name,
                // Derived the same way the live path does, so the key shapes cannot drift.
                &get_flow_name::<hyperswitch_domain_models::router_flow_types::Authorize>()?,
                payment_method,
                payment_method_type,
            );

            let rollout_result = match config_source {
                UcsConfigSource::Database => {
                    should_execute_based_on_rollout_with_precedence(state, &rollout_keys).await?
                }
                UcsConfigSource::Superposition => {
                    should_execute_based_on_rollout_with_precedence_from_superposition(
                        state,
                        consts::superposition::UCS_ROLLOUT_CONFIG,
                        Some(superposition_context),
                    )
                    .await?
                }
            };

            let connector_integration_type =
                determine_connector_integration_type(state, connector_enum).await?;

            // `previous_gateway` is left unset deliberately: this asks whether the configuration
            // admits UCS at all, which is what decides whether both arms can run there.
            let (gateway_system, _execution_path) = decide_execution_path(
                connector_integration_type,
                None,
                resolve_execution_mode(rollout_result.execution_mode, ucs_availability),
            )?;

            Ok(matches!(
                gateway_system,
                GatewaySystem::UnifiedConnectorService
            ))
        }
    }
}

fn decide_execution_path(
    connector_type: ConnectorIntegrationType,
    previous_gateway: Option<GatewaySystem>,
    execution_mode: ExecutionMode,
) -> RouterResult<(GatewaySystem, ExecutionPath)> {
    match connector_type {
        // UCS-only connectors always use UCS
        ConnectorIntegrationType::UcsConnector => Ok((
            GatewaySystem::UnifiedConnectorService,
            ExecutionPath::UnifiedConnectorService,
        )),
        ConnectorIntegrationType::DirectandUCSConnector => {
            match (previous_gateway, execution_mode) {
                (Some(GatewaySystem::Direct), ExecutionMode::NotApplicable) => {
                    // Previous gateway was Direct, continue using Direct
                    Ok((GatewaySystem::Direct, ExecutionPath::Direct))
                }
                (Some(GatewaySystem::Direct), ExecutionMode::Primary) => {
                    // Previous gateway was Direct, continue using Direct
                    Ok((GatewaySystem::Direct, ExecutionPath::Direct))
                }
                (Some(GatewaySystem::Direct), ExecutionMode::Shadow) => {
                    // Previous gateway was Direct, but now UCS is in shadow mode for comparison
                    Ok((
                        GatewaySystem::Direct,
                        ExecutionPath::ShadowUnifiedConnectorService,
                    ))
                }
                (Some(GatewaySystem::UnifiedConnectorService), ExecutionMode::NotApplicable) => {
                    // Previous gateway was UCS, continue using Direct as the config key has notapplicable execution mode
                    Ok((GatewaySystem::Direct, ExecutionPath::Direct))
                }
                (Some(GatewaySystem::UnifiedConnectorService), ExecutionMode::Primary) => {
                    // previous gateway was UCS, and config key has execution mode primary - continue using UCS
                    Ok((
                        GatewaySystem::UnifiedConnectorService,
                        ExecutionPath::UnifiedConnectorService,
                    ))
                }
                (Some(GatewaySystem::UnifiedConnectorService), ExecutionMode::Shadow) => {
                    // previous gateway was UCS, but now UCS is in shadow mode for comparison
                    Ok((
                        GatewaySystem::Direct,
                        ExecutionPath::ShadowUnifiedConnectorService,
                    ))
                }
                (None, ExecutionMode::Primary) => {
                    // Fresh payment for a UCS-enabled connector - use UCS as primary
                    Ok((
                        GatewaySystem::UnifiedConnectorService,
                        ExecutionPath::UnifiedConnectorService,
                    ))
                }
                (None, ExecutionMode::Shadow) => {
                    // Fresh payment for UCS-enabled connector with shadow mode - use shadow UCS
                    Ok((
                        GatewaySystem::Direct,
                        ExecutionPath::ShadowUnifiedConnectorService,
                    ))
                }
                (None, ExecutionMode::NotApplicable) => {
                    // Fresh payment request for direct connector - use direct gateway
                    Ok((GatewaySystem::Direct, ExecutionPath::Direct))
                }
            }
        }
    }
}

/// The merchant level of a rollout key: merchant, connector, payment method and flow.
///
/// The finest of the four precedence levels, and the only one that varies by connector or
/// payment method. Shared with the kill switch so a trip targets exactly the key that enabled
/// the traffic.
pub fn build_merchant_rollout_scope(
    merchant_id: &str,
    connector_name: &str,
    flow_name: &str,
    payment_method: common_enums::PaymentMethod,
    payment_method_type: Option<PaymentMethodType>,
) -> String {
    let payment_method_str = payment_method.to_string();

    match flow_name {
        // Refund and dispute keys carry no payment method.
        "Execute" | "RSync" | "Accept" | "Evidence" | "Defend" => {
            format!("{merchant_id}_{connector_name}_{flow_name}")
        }

        _ => match payment_method {
            // These payment methods are discriminated further by payment method type.
            common_enums::PaymentMethod::Wallet
            | common_enums::PaymentMethod::BankRedirect
            | common_enums::PaymentMethod::Voucher
            | common_enums::PaymentMethod::PayLater => {
                let payment_method_type_str = payment_method_type
                    .map(|pmt| pmt.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                format!(
                    "{merchant_id}_{connector_name}_{payment_method_str}_{payment_method_type_str}_{flow_name}"
                )
            }
            common_enums::PaymentMethod::Card
            | common_enums::PaymentMethod::CardRedirect
            | common_enums::PaymentMethod::Upi
            | common_enums::PaymentMethod::Crypto
            | common_enums::PaymentMethod::Reward
            | common_enums::PaymentMethod::BankDebit
            | common_enums::PaymentMethod::RealTimePayment
            | common_enums::PaymentMethod::BankTransfer
            | common_enums::PaymentMethod::GiftCard
            | common_enums::PaymentMethod::MobilePayment
            | common_enums::PaymentMethod::NetworkToken
            | common_enums::PaymentMethod::OpenBanking => {
                format!("{merchant_id}_{connector_name}_{payment_method_str}_{flow_name}")
            }
        },
    }
}

/// The caller tries keys highest -> lowest and uses the first match found.
/// Builds rollout config keys in ascending precedence order (lowest -> highest):
/// 1. `ucs_rollout_config_<org_id>`                                         -- org level
/// 2. `ucs_rollout_config_<org_id>_<merchant_id>`                           -- org + merchant
/// 3. `ucs_rollout_config_<org_id>_<merchant_id>_<connector>_...`           -- org + merchant + connector
/// 4. `ucs_rollout_config_<merchant_id>_<connector>_...`                    -- merchant + connector (highest)
///
/// The caller iterates highest -> lowest and uses the first match found.
fn build_rollout_keys_and_context(
    org_id: &str,
    merchant_id: &str,
    connector_name: &str,
    flow_name: &str,
    payment_method: common_enums::PaymentMethod,
    payment_method_type: Option<PaymentMethodType>,
) -> (Vec<String>, superposition::ConfigContext) {
    let scope = build_merchant_rollout_scope(
        merchant_id,
        connector_name,
        flow_name,
        payment_method,
        payment_method_type,
    );
    let keys = build_rollout_keys_for_scope(org_id, merchant_id, &scope);

    let mut context = superposition::ConfigContext::new()
        .with("organization_id", org_id)
        .with("processor_merchant_id", merchant_id)
        .with("connector", connector_name)
        .with("flow_name", flow_name);

    // Refund and dispute scopes have no payment-method dimension.
    if !matches!(
        flow_name,
        "Execute" | "RSync" | "Accept" | "Evidence" | "Defend"
    ) {
        context = context.with("payment_method", &payment_method.to_string());
        if matches!(
            payment_method,
            common_enums::PaymentMethod::Wallet
                | common_enums::PaymentMethod::BankRedirect
                | common_enums::PaymentMethod::Voucher
                | common_enums::PaymentMethod::PayLater
        ) {
            let payment_method_type = payment_method_type
                .map(|pmt| pmt.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            context = context.with("payment_method_type", &payment_method_type);
        }
    }

    (keys, context)
}

fn build_rollout_keys_for_scope(org_id: &str, merchant_id: &str, scope: &str) -> Vec<String> {
    let prefix = consts::UCS_ROLLOUT_PERCENT_CONFIG_PREFIX;
    vec![
        format!("{prefix}_{org_id}"),
        format!("{prefix}_{org_id}_{merchant_id}"),
        format!("{prefix}_{org_id}_{scope}"),
        format!("{prefix}_{scope}"),
    ]
}

/// Build rollout key for payouts — single key, org-level precedence not applied to payouts yet.
fn build_rollout_keys_and_context_for_payouts(
    merchant_id: &str,
    connector_name: &str,
    flow_name: &str,
    payment_method_type: Option<PaymentMethodType>,
) -> (Vec<String>, superposition::ConfigContext) {
    let pmt = payment_method_type
        .map(|t| t.to_string())
        .unwrap_or_else(|| "unknown".to_string());

    let context = superposition::ConfigContext::new()
        .with("processor_merchant_id", merchant_id)
        .with("connector", connector_name)
        .with("flow_name", flow_name)
        .with("payment_method_type", &pmt);

    let keys = vec![format!(
        "{}_{}_{}_{}_{}",
        consts::UCS_ROLLOUT_PERCENT_CONFIG_PREFIX,
        merchant_id,
        connector_name,
        pmt,
        flow_name
    )];

    (keys, context)
}

/// Extracts the gateway system from the payment intent's feature metadata
/// Returns None if metadata is missing, corrupted, or doesn't contain gateway_system
pub fn extract_gateway_system_from_payment_intent<F: Clone, D>(
    payment_data: &D,
) -> Option<GatewaySystem>
where
    D: OperationSessionGetters<F>,
{
    #[cfg(feature = "v1")]
    {
        payment_data
            .get_payment_intent()
            .feature_metadata
            .as_ref()
            .and_then(|metadata| {
                // Try to parse the JSON value as FeatureMetadata
                // Log errors but don't fail the flow for corrupted metadata
                match serde_json::from_value::<FeatureMetadata>(metadata.clone().expose()) {
                    Ok(feature_metadata) => feature_metadata.gateway_system,
                    Err(err) => {
                        router_env::logger::warn!(
                            "Failed to parse feature_metadata for gateway_system extraction: {}",
                            err
                        );
                        None
                    }
                }
            })
    }
    #[cfg(feature = "v2")]
    {
        None // V2 does not use feature metadata for gateway system tracking
    }
}

/// Updates the payment intent's feature metadata to track the gateway system being used
#[cfg(feature = "v1")]
pub fn update_gateway_system_in_feature_metadata<F: Clone, D>(
    payment_data: &mut D,
    gateway_system: GatewaySystem,
) -> RouterResult<()>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    let mut payment_intent = payment_data.get_payment_intent().clone();

    let existing_metadata = payment_intent.feature_metadata.as_ref();

    let mut feature_metadata = match existing_metadata {
        Some(metadata) => serde_json::from_value::<FeatureMetadata>(metadata.clone().expose())
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "Failed to deserialize existing feature metadata while updating gateway system",
            )?,
        None => FeatureMetadata::default(),
    };

    feature_metadata.gateway_system = Some(gateway_system);

    let updated_metadata = serde_json::to_value(feature_metadata)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize feature metadata")?;

    payment_intent.feature_metadata = Some(Secret::new(updated_metadata));
    payment_data.set_payment_intent(payment_intent);

    Ok(())
}

pub async fn should_call_unified_connector_service_for_webhooks(
    state: &SessionState,
    processor: &Processor,
    connector_name: &str,
    connector_integration_type: ConnectorIntegrationType,
) -> RouterResult<(ExecutionPath, Vec<api_models::webhooks::WebhookFlow>)> {
    // Extract context information
    let merchant_id = processor.get_account().get_id().get_string_repr();

    let flow_name = "Webhooks";

    // For webhooks, there is no previous gateway system to consider (webhooks are stateless)
    let previous_gateway = None;

    let config_source = get_ucs_config_source(state);
    let (ucs_availability, rollout_result) = match config_source {
        UcsConfigSource::Database => {
            should_call_ucs_for_webhooks_via_db(state, processor, connector_name).await?
        }
        UcsConfigSource::Superposition => {
            should_call_ucs_for_webhooks_via_superposition(state, processor, connector_name).await?
        }
    };

    // Use the same decision logic as payments, with no call_connector_action to consider
    let (gateway_system, execution_path) = if ucs_availability == UcsAvailability::Disabled {
        router_env::logger::debug!("UCS is disabled for webhooks, using Direct gateway");
        (GatewaySystem::Direct, ExecutionPath::Direct)
    } else {
        let execution_mode = resolve_execution_mode(
            rollout_result.rollout_execution_result.execution_mode,
            ucs_availability,
        );

        decide_execution_path(connector_integration_type, previous_gateway, execution_mode)?
    };

    router_env::logger::info!(
        ?config_source,
        "Webhook gateway decision: gateway={:?}, execution_path={:?} - merchant_id={}, connector={}, flow={}",
        gateway_system,
        execution_path,
        merchant_id,
        connector_name,
        flow_name,
    );

    Ok((execution_path, rollout_result.webhook_flows))
}

async fn should_call_ucs_for_webhooks_via_db(
    state: &SessionState,
    processor: &Processor,
    connector_name: &str,
) -> RouterResult<(UcsAvailability, WebhookRolloutExecutionResult)> {
    let ucs_availability = check_ucs_availability(state).await;
    let rollout_key = format!(
        "{}_{}_{}_Webhooks",
        consts::UCS_ROLLOUT_PERCENT_CONFIG_PREFIX,
        processor.get_account().get_id().get_string_repr(),
        connector_name,
    );
    let rollout_result = should_execute_based_on_rollout::<
        WebhookRolloutConfig,
        WebhookRolloutExecutionResult,
    >(state, &rollout_key)
    .await?;
    Ok((ucs_availability, rollout_result))
}

async fn should_call_ucs_for_webhooks_via_superposition(
    state: &SessionState,
    processor: &Processor,
    connector_name: &str,
) -> RouterResult<(UcsAvailability, WebhookRolloutExecutionResult)> {
    let ucs_availability = check_ucs_availability_from_superposition(state).await;
    let context = superposition::ConfigContext::new()
        .with(
            "organization_id",
            processor.get_account().get_org_id().get_string_repr(),
        )
        .with(
            "processor_merchant_id",
            processor.get_account().get_id().get_string_repr(),
        )
        .with("connector", connector_name)
        .with("flow_name", "Webhooks");
    let rollout_result = should_execute_based_on_rollout_from_superposition::<
        WebhookRolloutConfig,
        WebhookRolloutExecutionResult,
    >(
        state,
        consts::superposition::UCS_ROLLOUT_CONFIG,
        Some(&context),
    )
    .await?;
    Ok((ucs_availability, rollout_result))
}

/// On a redirect-complete callback the inbound request carries only redirect params, so
/// `payment_method_data` is `None`. UCS still requires `payment_method` on the authorize call,
/// so rebuild a minimal one from the attempt's payment method type.
///
/// For Google Pay the card details (type, network, last4) come from the non-sensitive
/// payment method data stored on the attempt. The Google Pay token itself is never persisted,
/// so its payload is empty: the connector settles the order it already holds and does not read it.
pub fn reconstruct_payment_method_data_for_redirect_completion(
    payment_method_type: Option<PaymentMethodType>,
    email: Option<common_utils::pii::Email>,
    additional_payment_method_data: Option<&api_models::payments::AdditionalPaymentData>,
) -> Option<hyperswitch_domain_models::payment_method_data::PaymentMethodData> {
    match payment_method_type {
        Some(PaymentMethodType::Paypal) => Some(
            hyperswitch_domain_models::payment_method_data::PaymentMethodData::Wallet(
                hyperswitch_domain_models::payment_method_data::WalletData::PaypalRedirect(
                    hyperswitch_domain_models::payment_method_data::PaypalRedirection {
                        email,
                        payer_id: None,
                    },
                ),
            ),
        ),
        Some(PaymentMethodType::GooglePay) => {
            let stored_google_pay = match additional_payment_method_data {
                Some(api_models::payments::AdditionalPaymentData::Wallet {
                    google_pay: Some(google_pay),
                    ..
                }) => Some(google_pay.as_ref()),
                _ => None,
            };
            let pm_type = stored_google_pay
                .and_then(|google_pay| google_pay.payment_method_data_type.clone())
                .unwrap_or_else(|| "CARD".to_string());
            let card_network = stored_google_pay
                .and_then(|google_pay| google_pay.card_network.clone())
                .unwrap_or_default();
            let card_details = stored_google_pay
                .and_then(|google_pay| google_pay.last4.clone())
                .unwrap_or_default();
            let description = if card_network.is_empty() || card_details.is_empty() {
                String::new()
            } else {
                format!("{card_network} {card_details}")
            };

            Some(
            hyperswitch_domain_models::payment_method_data::PaymentMethodData::Wallet(
                hyperswitch_domain_models::payment_method_data::WalletData::GooglePay(
                    hyperswitch_domain_models::payment_method_data::GooglePayWalletData {
                        pm_type,
                        description,
                        info: hyperswitch_domain_models::payment_method_data::GooglePayPaymentMethodInfo {
                            card_network,
                            card_details,
                            assurance_details: None,
                            card_funding_source: None,
                        },
                        tokenization_data: common_types::payments::GpayTokenizationData::Encrypted(
                            common_types::payments::GpayEcryptedTokenizationData {
                                token_type: "PAYMENT_GATEWAY".to_string(),
                                token: String::new(),
                                auth_method: None,
                            },
                        ),
                    },
                ),
            ),
        )
        }
        _ => None,
    }
}

pub fn build_unified_connector_service_payment_method(
    payment_method_data: hyperswitch_domain_models::payment_method_data::PaymentMethodData,
    payment_method_type: Option<PaymentMethodType>,
    payment_method_token: Option<&PaymentMethodToken>,
    connector_meta_data: Option<&common_utils::pii::SecretSerdeValue>,
) -> CustomResult<payments_grpc::PaymentMethod, UnifiedConnectorServiceError> {
    // A connector tokenization token settles for any payment method, including wallets.
    // The token message carries the payment method it was minted from.
    if let Some(PaymentMethodToken::Token(token)) = payment_method_token {
        let token_payment_method_type = match &payment_method_data {
            hyperswitch_domain_models::payment_method_data::PaymentMethodData::Wallet(
                hyperswitch_domain_models::payment_method_data::WalletData::ApplePay(_),
            ) => {
                Some(payments_grpc::token_payment_method_type::TokenPaymentMethod::ApplePay.into())
            }
            hyperswitch_domain_models::payment_method_data::PaymentMethodData::Wallet(
                hyperswitch_domain_models::payment_method_data::WalletData::GooglePay(_),
            ) => {
                Some(payments_grpc::token_payment_method_type::TokenPaymentMethod::GooglePay.into())
            }
            hyperswitch_domain_models::payment_method_data::PaymentMethodData::PayLater(
                hyperswitch_domain_models::payment_method_data::PayLaterData::KlarnaRedirect {}
                | hyperswitch_domain_models::payment_method_data::PayLaterData::KlarnaSdk { .. },
            ) => Some(payments_grpc::token_payment_method_type::TokenPaymentMethod::Klarna.into()),
            _ => None,
        };
        return Ok(payments_grpc::PaymentMethod {
            payment_method: Some(PaymentMethod::Token(
                payments_grpc::TokenPaymentMethodType {
                    token: Some(token.clone()),
                    token_payment_method_type,
                },
            )),
        });
    }
    match payment_method_data {
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::Card(card) => {
            let card_exp_month = card
                .get_card_expiry_month_2_digit()
                .attach_printable("Failed to extract 2-digit expiry month from card")
                .change_context(UnifiedConnectorServiceError::InvalidDataFormat {
                    field_name: "card_exp_month".into(),
                })?
                .peek()
                .to_string();

            let card_network = card
                .card_network
                .clone()
                .map(payments_grpc::CardNetwork::foreign_from);

            let card_details = CardDetails {
                card_number: Some(
                    CardNumber::from_str(&card.card_number.get_card_no()).change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse card number".to_string(),
                        ),
                    )?,
                ),
                card_exp_month: Some(card_exp_month.into()),
                card_exp_year: Some(card.card_exp_year.expose().into()),
                card_cvc: Some(card.card_cvc.expose().into()),
                card_holder_name: card.card_holder_name.map(|name| name.expose().into()),
                card_issuer: card.card_issuer.clone(),
                card_network: card_network.map(|card_network| card_network.into()),
                card_type: card.card_type.clone(),
                bank_code: card.bank_code.clone(),
                nick_name: card.nick_name.map(|n| n.expose()),
                card_issuing_country_alpha2: card.card_issuing_country.clone(),
            };

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::Card(card_details)),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::CardWithOptionalCVC(
            card,
        ) => {
            let card_exp_month = card
                .get_card_expiry_month_2_digit()
                .attach_printable("Failed to extract 2-digit expiry month from card")
                .change_context(UnifiedConnectorServiceError::InvalidDataFormat {
                    field_name: "card_exp_month".into(),
                })?
                .peek()
                .to_string();

            let card_network = card
                .card_network
                .clone()
                .map(payments_grpc::CardNetwork::foreign_from);

            let card_details = CardDetailsWithNoCvc {
                card_number: Some(
                    CardNumber::from_str(&card.card_number.get_card_no()).change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse card number".to_string(),
                        ),
                    )?,
                ),
                card_exp_month: Some(card_exp_month.into()),
                card_exp_year: Some(card.card_exp_year.expose().into()),
                card_holder_name: card.card_holder_name.map(|name| name.expose().into()),
                card_issuer: card.card_issuer.clone(),
                card_network: card_network.map(|card_network| card_network.into()),
                card_type: card.card_type.clone(),
                bank_code: card.bank_code.clone(),
                nick_name: card.nick_name.map(|n| n.expose()),
                card_issuing_country_alpha2: card.card_issuing_country.clone(),
            };

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::CardWithNoCvc(card_details)),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::CardRedirect(
            card_redirect_data,
        ) => {
            let card_redirect_type = match card_redirect_data {
                hyperswitch_domain_models::payment_method_data::CardRedirectData::Knet {} => {
                    payments_grpc::card_redirect::CardRedirectType::Knet
                }
                hyperswitch_domain_models::payment_method_data::CardRedirectData::Benefit {} => {
                    payments_grpc::card_redirect::CardRedirectType::Benefit
                }
                hyperswitch_domain_models::payment_method_data::CardRedirectData::MomoAtm {} => {
                    payments_grpc::card_redirect::CardRedirectType::MomoAtm
                }
                hyperswitch_domain_models::payment_method_data::CardRedirectData::CardRedirect {} => {
                    payments_grpc::card_redirect::CardRedirectType::CardRedirect
                }
            };

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::CardRedirect(payments_grpc::CardRedirect {
                    r#type: card_redirect_type.into(),
                })),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::Upi(upi_data) => {
            let upi_type = match upi_data {
                hyperswitch_domain_models::payment_method_data::UpiData::UpiCollect(
                    upi_collect_data,
                ) => {
                    let upi_details = payments_grpc::UpiCollect {
                        vpa_id: upi_collect_data.vpa_id.map(|vpa| vpa.expose().into()),
                        upi_source: upi_collect_data
                            .upi_source
                            .map(payments_grpc::UpiSource::foreign_try_from)
                            .transpose()?
                            .map(|upi_source| upi_source.into()),
                    };
                    PaymentMethod::UpiCollect(upi_details)
                }
                hyperswitch_domain_models::payment_method_data::UpiData::UpiIntent(upi_intent_data) => {
                    let upi_details = payments_grpc::UpiIntent {
                        app_name: upi_intent_data.app_name,
                        upi_source: upi_intent_data
                            .upi_source
                            .map(payments_grpc::UpiSource::foreign_try_from)
                            .transpose()?
                            .map(|upi_source| upi_source.into()),
                    };
                    PaymentMethod::UpiIntent(upi_details)
                }
                hyperswitch_domain_models::payment_method_data::UpiData::UpiQr(upi_qr_data) => {
                    let upi_details = payments_grpc::UpiQr {
                        upi_source: upi_qr_data
                            .upi_source
                            .map(payments_grpc::UpiSource::foreign_try_from)
                            .transpose()?
                            .map(|upi_source| upi_source.into()),
                    };
                    PaymentMethod::UpiQr(upi_details)
                }
            };

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(upi_type),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::BankRedirect(
            bank_redirect_data,
        ) => match bank_redirect_data {
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OpenBankingUk {
                issuer,
                country,
            } => {
                let open_banking_uk = payments_grpc::OpenBankingUk {
                    issuer: issuer.map(|issuer| issuer.to_string()),
                    country: country.map(|country| country.to_string()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OpenBankingUk(open_banking_uk)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OpenBanking {
                account_number,
                sort_code,
                iban,
                account_holder_name,
                additional_details,
                bank_name: _,
            } => {
                let open_banking = payments_grpc::OpenBanking {
                    bank_name: None,
                    account_number: account_number.map(|v| v.expose().into()),
                    sort_code: sort_code.map(|v| v.expose().into()),
                    iban: iban.map(|v| v.expose().into()),
                    account_holder_name: account_holder_name.map(|v| v.expose().into()),
                    additional_details: additional_details
                        .and_then(|v| serde_json::to_string(v.peek()).ok())
                        .map(Secret::new),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OpenBanking(open_banking)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Ideal { bank_name } => {
                let ideal = payments_grpc::Ideal {
                    bank_name: bank_name.map(payments_grpc::BankNames::foreign_try_from)
                    .transpose()?
                    .map(|b| b.into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Ideal(ideal)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Giropay {
                bank_account_bic,
                bank_account_iban,
                country,
            } => {
                let giropay = payments_grpc::Giropay {
                    bank_account_bic: bank_account_bic.map(|v| v.expose().into()),
                    bank_account_iban: bank_account_iban.map(|v| v.expose().into()),
                    country: country.and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                    .map(|country| country.into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Giropay(giropay)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Eps { bank_name, country } => {
                let eps = payments_grpc::Eps {
                    bank_name: bank_name.map(payments_grpc::BankNames::foreign_try_from)
                    .transpose()?
                    .map(|b| b.into()),
                    country: country.and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                    .map(|country| country.into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Eps(eps)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Sofort { country, preferred_language } => {
                let sofort = payments_grpc::Sofort {
                    country: country.and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                    .map(|country| country.into()),
                    preferred_language,
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Sofort(sofort)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Przelewy24 { bank_name } => {
                let p24 = payments_grpc::Przelewy24 {
                    bank_name: bank_name.map(payments_grpc::BankNames::foreign_try_from)
                    .transpose()?
                    .map(|b| b.into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Przelewy24(p24)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Blik { blik_code}  => {
                let blik = payments_grpc::Blik {
                    blik_code,
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Blik(blik)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Trustly {
                country,
                account_holder_name,
                additional_details,
                bank_name,
                bank_last_digits,
                connector_instrument_id,
            } => {
                let trustly = payments_grpc::Trustly {
                    country: country
                        .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                        .map(|c| c.into()),
                    bank_last_digits: bank_last_digits.map(|v| v.expose().into()),
                    account_holder_name: account_holder_name.map(|v| v.expose().into()),
                    connector_instrument_id: connector_instrument_id
                        .map(|v| v.expose().into()),
                    additional_details: additional_details
                        .and_then(|v| serde_json::to_string(v.peek()).ok())
                        .map(Secret::new),
                    bank_name: bank_name
                        .map(payments_grpc::BankNames::foreign_try_from)
                        .transpose()?
                        .map(|b| b.into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Trustly(trustly)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Interac {
                country,
                email,
            } => {
                let interac = payments_grpc::Interac {
                    country: country
                        .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                        .map(|c| c.into()),
                    email: email.map(|e| e.expose().expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Interac(interac)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Bizum { } => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Bizum(payments_grpc::Bizum{})),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::LocalBankRedirect { } => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::LocalBankRedirect(payments_grpc::LocalBankRedirect{})),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OnlineBankingCzechRepublic {
                issuer
            } => {
                let online_banking_czech_republic = payments_grpc::OnlineBankingCzechRepublic {
                    issuer: payments_grpc::BankNames::foreign_try_from(issuer)?.into(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OnlineBankingCzechRepublic(online_banking_czech_republic)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OnlineBankingFinland {
                email
            } => {
                let online_banking_finland = payments_grpc::OnlineBankingFinland {
                    email: email.map(|e| e.expose().expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OnlineBankingFinland(online_banking_finland)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OnlineBankingPoland {
                issuer
            } => {
                let online_banking_poland = payments_grpc::OnlineBankingPoland {
                    issuer: payments_grpc::BankNames::foreign_try_from(issuer)?.into(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OnlineBankingPoland(online_banking_poland)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OnlineBankingSlovakia {
                issuer
            } => {
                let online_banking_slovakia = payments_grpc::OnlineBankingSlovakia {
                    issuer: payments_grpc::BankNames::foreign_try_from(issuer)?.into(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OnlineBankingSlovakia(online_banking_slovakia)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OnlineBankingThailand {
                issuer
            } => {
                let online_banking_thailand = payments_grpc::OnlineBankingThailand {
                    issuer: payments_grpc::BankNames::foreign_try_from(issuer)?.into(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OnlineBankingThailand(online_banking_thailand)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::Eft {
                provider,
            } => {
                let eft_bank_redirect = payments_grpc::EftBankRedirect { provider };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::EftBankRedirect(eft_bank_redirect)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::BancontactCard {
                card_number,
                card_exp_month,
                card_exp_year,
                card_holder_name,
            } => {
                let bancontact = payments_grpc::BancontactCard {
                    card_number: card_number.map(|v| CardNumber::from_str(&v.get_card_no())).transpose()
                        .change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse card number".to_string(),
                        ),
                    )?,
                    card_exp_month: card_exp_month.map(|v| v.expose().into()),
                    card_exp_year: card_exp_year.map(|v| v.expose().into()),
                    card_holder_name: card_holder_name.map(|v| v.expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::BancontactCard(bancontact)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankRedirectData::OnlineBankingFpx { issuer }  => {
                let online_banking_fpx = payments_grpc::OnlineBankingFpx {
                    issuer: payments_grpc::BankNames::foreign_try_from(issuer)?.into(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::OnlineBankingFpx(online_banking_fpx)),
                })
            }
        },
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::RealTimePayment(
            bank_transfer_data,
        ) => match *bank_transfer_data {
            hyperswitch_domain_models::payment_method_data::RealTimePaymentData::DuitNow {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::DuitNow(
                    payments_grpc::DuitNow {  }
                )),
            }),
            _ => Err(UnifiedConnectorServiceError::NotImplemented(format!(
                "Unimplemented payment method subtype: {payment_method_type:?}"
            ))
            .into()),
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::BankTransfer(
            bank_transfer_data,
        ) => match *bank_transfer_data {
            hyperswitch_domain_models::payment_method_data::BankTransferData::AchBankTransfer {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::AchBankTransfer(
                    payments_grpc::AchBankTransfer {  }
                )),
            }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::BacsBankTransfer {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::BacsBankTransfer(
                    payments_grpc::BacsBankTransfer {  }
                )),
            }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::SepaBankTransfer {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::SepaBankTransfer(
                    payments_grpc::SepaBankTransfer {  }
                )),
            }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::MultibancoBankTransfer {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::MultibancoBankTransfer(
                    payments_grpc::MultibancoBankTransfer {  }
                )),
            }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::Pix {
                pix_key,
                cpf,
                cnpj,
                source_bank_account_id,
                destination_bank_account_id,
                expiry_date,
            } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::Pix(payments_grpc::PixPayment {
                    pix_key: pix_key.map(|v| v.expose().into()),
                    cpf: cpf.map(|v| v.expose().into()),
                    cnpj: cnpj.map(|v| v.expose().into()),
                    source_bank_account_id: source_bank_account_id.map(|v| v.expose_inner()),
                    destination_bank_account_id: destination_bank_account_id.map(|v| v.expose_inner()),
                    expiry_date: expiry_date.map(|dt| {
                        dt.format(&time::format_description::well_known::Iso8601::DEFAULT)
                            .unwrap_or_default()
                    }),
                })),
            }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::PixAutomaticoPush { .. }
            | hyperswitch_domain_models::payment_method_data::BankTransferData::PixAutomaticoQr {}
            | hyperswitch_domain_models::payment_method_data::BankTransferData::PixEmv {}
            | hyperswitch_domain_models::payment_method_data::BankTransferData::PixQr {} => {
                Err(UnifiedConnectorServiceError::NotImplemented(format!(
                    "Unimplemented payment method subtype: {payment_method_type:?}"
                ))
                .into())
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::PermataBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::PermataBankTransfer(
                        payments_grpc::PermataBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::BcaBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::BcaBankTransfer(
                        payments_grpc::BcaBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::BniVaBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::BniVaBankTransfer(
                        payments_grpc::BniVaBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::BriVaBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::BriVaBankTransfer(
                        payments_grpc::BriVaBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::CimbVaBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::CimbVaBankTransfer(
                        payments_grpc::CimbVaBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::DanamonVaBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::DanamonVaBankTransfer(
                        payments_grpc::DanamonVaBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::MandiriVaBankTransfer {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::MandiriVaBankTransfer(
                        payments_grpc::MandiriVaBankTransfer {},
                    )),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankTransferData::LocalBankTransfer {bank_code} =>
                Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::LocalBankTransfer(payments_grpc::LocalBankTransfer {
                            bank_code,
                        })),
                    }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::IndonesianBankTransfer {bank_name} =>
                Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::IndonesianBankTransfer(payments_grpc::IndonesianBankTransfer {
                            bank_name: bank_name.map(payments_grpc::BankNames::foreign_try_from).transpose()?.map(|b| b.into()),
                        })),
                    }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::Pse {} =>
                Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Pse(payments_grpc::Pse {})),
                    }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::InstantBankTransfer {} =>
                Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::InstantBankTransfer(payments_grpc::InstantBankTransfer {})),
                    }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::InstantBankTransferFinland {} =>
                Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::InstantBankTransferFinland(payments_grpc::InstantBankTransferFinland {})),
                    }),
            hyperswitch_domain_models::payment_method_data::BankTransferData::InstantBankTransferPoland {} =>
                Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::InstantBankTransferPoland(payments_grpc::InstantBankTransferPoland {})),
                    }),
        },
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::PayLater(
            pay_later_data,
        ) => match pay_later_data {
            hyperswitch_domain_models::payment_method_data::PayLaterData::KlarnaRedirect {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::Klarna(
                    payments_grpc::Klarna {  }
                )),
            }),
            hyperswitch_domain_models::payment_method_data::PayLaterData::AffirmRedirect {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::Affirm(
                    payments_grpc::Affirm {  }
                )),
            }),
            hyperswitch_domain_models::payment_method_data::PayLaterData::AfterpayClearpayRedirect {  } => Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::AfterpayClearpay(
                    payments_grpc::AfterpayClearpay {  }
                )),
            }),
            _ => Err(UnifiedConnectorServiceError::NotImplemented(format!(
                "Unimplemented payment method subtype: {payment_method_type:?}"
            ))
            .into()),
        },
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::Reward => {
            match payment_method_type {
                Some(PaymentMethodType::ClassicReward) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::ClassicReward(ClassicReward {})),
                }),
                Some(PaymentMethodType::Evoucher) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::EVoucher(EVoucher {})),
                }),
                None | Some(_) => Err(UnifiedConnectorServiceError::NotImplemented(format!(
                    "Unimplemented payment method subtype: {payment_method_type:?}"
                ))
                .into()),
            }
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::Wallet(wallet_data) => {
            match wallet_data {
                hyperswitch_domain_models::payment_method_data::WalletData::Mifinity(
                    mifinity_data,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::MifinityRedirect(payments_grpc::MifinityRedirectWallet {
                        date_of_birth: Some(mifinity_data.date_of_birth.peek().to_string().into()),
                        language_preference: mifinity_data.language_preference,
                    })),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::ApplePay(
                    apple_pay_wallet_data
                ) => match payment_method_token {
                    // A connector token minted by the PaymentMethodToken pre-step (e.g. a
                    // Paysafe payment handle) supersedes the wallet payload: the settle
                    // leg must reference the handle, not re-send the PKPaymentToken.
                    // Mirrors the Card arm above.
                    Some(PaymentMethodToken::Token(token)) => {
                        let token_payment_method = payments_grpc::TokenPaymentMethodType {
                            token: Some(token.clone()),
                            token_payment_method_type: Some(
                                payments_grpc::token_payment_method_type::TokenPaymentMethod::ApplePay
                                    .into(),
                            ),
                        };
                        Ok(payments_grpc::PaymentMethod {
                            payment_method: Some(PaymentMethod::Token(token_payment_method)),
                        })
                    }
                    _ => {
                        let apple_pay_payment_data = get_apple_pay_payment_data(
                            &apple_pay_wallet_data.payment_data,
                            payment_method_token,
                        );

                        let payment_data =
                            payments_grpc::apple_wallet::payment_data::PaymentData::foreign_try_from(
                                &apple_pay_payment_data,
                            )?;

                        Ok(payments_grpc::PaymentMethod {
                            payment_method: Some(PaymentMethod::ApplePaySdk(payments_grpc::AppleWallet {
                                payment_data: Some(payments_grpc::apple_wallet::PaymentData {
                                    payment_data: Some(payment_data),
                                }),
                                payment_method: Some(payments_grpc::apple_wallet::PaymentMethod {
                                    display_name: apple_pay_wallet_data.payment_method.display_name,
                                    network: apple_pay_wallet_data.payment_method.network,
                                    r#type: apple_pay_wallet_data.payment_method.pm_type,
                                }),
                                transaction_identifier: apple_pay_wallet_data.transaction_identifier,
                            })),
                        })
                    }
                },
                hyperswitch_domain_models::payment_method_data::WalletData::GooglePay(
                    google_pay_wallet_data,
                ) => {
                    let google_pay_tokenization_data = get_google_pay_tokenization_data(
                        &google_pay_wallet_data.tokenization_data,
                        payment_method_token,
                        connector_meta_data,
                    );

                    let tokenization_data =
                        payments_grpc::google_wallet::tokenization_data::TokenizationData::foreign_try_from(
                            &google_pay_tokenization_data,
                        )?;

                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::GooglePaySdk(payments_grpc::GoogleWallet {
                            r#type: google_pay_wallet_data.pm_type,
                            description: google_pay_wallet_data.description,
                            info: Some(payments_grpc::google_wallet::PaymentMethodInfo {
                                card_network: google_pay_wallet_data.info.card_network,
                                card_details: google_pay_wallet_data.info.card_details,
                                assurance_details: google_pay_wallet_data.info.assurance_details.map(|details| {
                                    payments_grpc::google_wallet::payment_method_info::AssuranceDetails {
                                        card_holder_authenticated: details.card_holder_authenticated,
                                        account_verified: details.account_verified,
                                    }
                                }),
                            }),
                            tokenization_data: Some(payments_grpc::google_wallet::TokenizationData {
                                tokenization_data: Some(tokenization_data),
                            }),
                        })),
                    })
                }
                hyperswitch_domain_models::payment_method_data::WalletData::GooglePayThirdPartySdk(
                    google_pay_sdk_data,
                ) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::GooglePayThirdPartySdk(
                            payments_grpc::GooglePayThirdPartySdkWallet {
                                token: google_pay_sdk_data.token.map(|t| t.expose().into()),
                            }
                        )),
                    })
                },
                hyperswitch_domain_models::payment_method_data::WalletData::ApplePayThirdPartySdk(
                    apple_pay_sdk_data,
                ) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::ApplePayThirdPartySdk(
                            payments_grpc::ApplePayThirdPartySdkWallet {
                                token: apple_pay_sdk_data.token.map(|t| t.expose().into()),
                            }
                        )),
                    })
                },
                hyperswitch_domain_models::payment_method_data::WalletData::PaypalSdk(
                    paypal_sdk_data,
                ) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::PaypalSdk(
                            payments_grpc::PaypalSdkWallet {
                                token: Some(paypal_sdk_data.token.into()),
                            }
                        )),
                    })
                },
                hyperswitch_domain_models::payment_method_data::WalletData::AmazonPayRedirect(
                    _,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::AmazonPayRedirect(
                        payments_grpc::AmazonPayRedirectWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::CashappQr(
                    _,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::CashappQr(
                        payments_grpc::CashappQrWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::WeChatPayQr(
                    _,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::WeChatPayQr(
                        payments_grpc::WeChatPayQrWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::AliPayRedirect(
                    _,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::AliPayRedirect(
                        payments_grpc::AliPayRedirectWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::AliPayHkRedirect(
                    _,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::AliPayHkRedirect(
                        payments_grpc::AliPayHkRedirectWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::RevolutPay(
                    _,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::RevolutPay(
                        payments_grpc::RevolutPayWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::BluecodeRedirect {} => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::BluecodeRedirect(
                        payments_grpc::BluecodeRedirectWallet {  }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::PaypalRedirect(
                    paypal_redirection,
                ) => Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::PaypalRedirect(
                        payments_grpc::PaypalRedirectWallet {
                            email: paypal_redirection.email.map(|e| e.expose().expose().into()),
                        }
                    )),
                }),
                hyperswitch_domain_models::payment_method_data::WalletData::Paze(paze_data) => {
                    let paze_wallet_data = get_paze_wallet_data(&paze_data, payment_method_token)?;
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::PazeSdk(payments_grpc::PazeWallet {
                            paze_data: Some(paze_wallet_data),
                        })),
                    })
                }
                hyperswitch_domain_models::payment_method_data::WalletData::GcashRedirect(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::GcashRedirect(
                            payments_grpc::GcashRedirectWallet {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::WalletData::Skrill(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::SkrillRedirect(
                            payments_grpc::SkrillRedirectWallet {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::WalletData::Neteller(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::NetellerRedirect(
                            payments_grpc::NetellerRedirectWallet {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::WalletData::WeroRedirect {} => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::WeroRedirect(
                            payments_grpc::WeroRedirectWallet {},
                        )),
                    })
                }
                _ => Err(UnifiedConnectorServiceError::NotImplemented(format!(
                    "Unimplemented payment method subtype: {payment_method_type:?}"
                ))
                .into()),
            }
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::Crypto(crypto_data) => {
            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::Crypto(CryptoCurrency {
                    pay_currency: crypto_data.pay_currency.clone(),
                    network: crypto_data.network.clone(),
                })),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::CardDetailsForNetworkTransactionId(card_nti_data) => {
            let card_details_for_nti = payments_grpc::CardDetailsForNetworkTransactionId::foreign_try_from(card_nti_data)?;

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::CardDetailsForNetworkTransactionId(card_details_for_nti)),
            })
        }
        // v1 only: the conversion it delegates to is v1-gated, matching the flow that produces
        // this variant.
        #[cfg(feature = "v1")]
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::NetworkTokenDetailsForNetworkTransactionId(token_nti_data) => {
            let network_token = payments_grpc::NetworkTokenData::foreign_try_from(token_nti_data)?;

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::NetworkToken(network_token)),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::NetworkToken(network_token_data) => {
            let network_token = payments_grpc::NetworkTokenData::foreign_try_from(network_token_data)?;

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::NetworkToken(network_token)),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::DecryptedWalletTokenDetailsForNetworkTransactionId(wallet_token_data) => {
            let decrypted_wallet_token_details = payments_grpc::DecryptedWalletTokenDetailsForNetworkTransactionId::foreign_try_from(wallet_token_data)?;

            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::DecryptedWalletTokenDetailsForNetworkTransactionId(decrypted_wallet_token_details)),
            })
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::BankDebit(
            bank_debit_data,
        ) => match bank_debit_data {
            hyperswitch_domain_models::payment_method_data::BankDebitData::AchBankDebit {
                account_number,
                routing_number,
                bank_account_holder_name,
                bank_name,
                bank_type,
                bank_holder_type,
            } => {
                let bank_name = bank_name
                    .map(payments_grpc::BankNames::foreign_try_from)
                    .transpose()?;
                let bank_type = bank_type
                    .map(payments_grpc::BankType::foreign_try_from)
                    .transpose()?;
                let bank_holder_type = bank_holder_type
                    .map(payments_grpc::BankHolderType::foreign_try_from)
                    .transpose()?;

                let ach = payments_grpc::Ach {
                    account_number: Some(account_number.expose().into()),
                    routing_number: Some(routing_number.expose().into()),
                    card_holder_name: None,
                    bank_account_holder_name: bank_account_holder_name
                        .map(|name| name.expose().into()),
                    bank_name: bank_name.map(Into::into).unwrap_or_default(),
                    bank_type: bank_type.map(Into::into).unwrap_or_default(),
                    bank_holder_type: bank_holder_type.map(Into::into).unwrap_or_default(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Ach(ach)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankDebitData::SepaBankDebit {
                iban,
                bank_account_holder_name,
            } => {
                let sepa = payments_grpc::Sepa {
                    iban: Some(iban.expose().into()),
                    bank_account_holder_name: bank_account_holder_name
                        .map(|name| name.expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Sepa(sepa)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankDebitData::BecsBankDebit {
                account_number,
                bsb_number,
                bank_account_holder_name,
            } => {
                let becs = payments_grpc::Becs {
                    account_number: Some(account_number.expose().into()),
                    bsb_number: Some(bsb_number.expose().into()),
                    bank_account_holder_name: bank_account_holder_name
                        .map(|name| name.expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Becs(becs)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankDebitData::BacsBankDebit {
                account_number,
                sort_code,
                bank_account_holder_name,
            } => {
                let bacs = payments_grpc::Bacs {
                    account_number: Some(account_number.expose().into()),
                    sort_code: Some(sort_code.expose().into()),
                    bank_account_holder_name: bank_account_holder_name
                        .map(|name| name.expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Bacs(bacs)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankDebitData::SepaGuarenteedBankDebit {
                iban,
                bank_account_holder_name,
            } => {
                let sepa_guaranteed_debit = payments_grpc::SepaGuaranteedDebit {
                    iban: Some(iban.expose().into()),
                    bank_account_holder_name: bank_account_holder_name
                        .map(|name| name.expose().into()),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::SepaGuaranteedDebit(sepa_guaranteed_debit)),
                })
            }
            hyperswitch_domain_models::payment_method_data::BankDebitData::EftDebitOrder {
                account_number,
                branch_code,
                bank_account_holder_name,
                bank_name,
                bank_type,
            } => {
                let bank_name = bank_name
                    .map(payments_grpc::BankNames::foreign_try_from)
                    .transpose()?;
                let bank_type = bank_type
                    .map(payments_grpc::BankType::foreign_try_from)
                    .transpose()?;

                let eft = payments_grpc::Eft {
                    account_number: Some(account_number.expose().into()),
                    branch_code: branch_code.map(|code| code.expose().into()),
                    bank_account_holder_name: bank_account_holder_name
                        .map(|name| name.expose().into()),
                    bank_name: bank_name.map(Into::into).unwrap_or_default(),
                    bank_type: bank_type.map(Into::into).unwrap_or_default(),
                };

                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::Eft(eft)),
                })
            }
        },
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::Voucher(voucher_data) => {
            match voucher_data {
                hyperswitch_domain_models::payment_method_data::VoucherData::Boleto(boleto_data) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Boleto(
                            payments_grpc::Boleto {
                                social_security_number: boleto_data
                                    .social_security_number
                                    .map(|ssn| ssn.expose()),
                                expiration_date: boleto_data.due_date.clone(),
                            },
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::Alfamart(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Alfamart(
                            payments_grpc::Alfamart {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::Indomaret(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Indomaret(
                            payments_grpc::Indomaret {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::Oxxo => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Oxxo(
                            payments_grpc::Oxxo {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::SevenEleven(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::SevenEleven(
                            payments_grpc::SevenEleven {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::Lawson(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Lawson(
                            payments_grpc::Lawson {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::MiniStop(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::MiniStop(
                            payments_grpc::MiniStop {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::FamilyMart(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::FamilyMart(
                            payments_grpc::FamilyMart {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::Seicomart(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::Seicomart(
                            payments_grpc::Seicomart {},
                        )),
                    })
                }
                hyperswitch_domain_models::payment_method_data::VoucherData::PayEasy(_) => {
                    Ok(payments_grpc::PaymentMethod {
                        payment_method: Some(PaymentMethod::PayEasy(
                            payments_grpc::PayEasy {},
                        )),
                    })
                }
                 _ => Err(UnifiedConnectorServiceError::NotImplemented(format!(
                "Unimplemented payment method subtype: {payment_method_type:?}"
            ))
            .into()),
            }
        }
        hyperswitch_domain_models::payment_method_data::PaymentMethodData::GiftCard(
            gift_card_data,
        ) => match *gift_card_data {
            hyperswitch_domain_models::payment_method_data::GiftCardData::PaySafeCard {} => {
                Ok(payments_grpc::PaymentMethod {
                    payment_method: Some(PaymentMethod::PaySafeCard(
                        payments_grpc::PaySafeCard {},
                    )),
                })
            }
            _ => Err(UnifiedConnectorServiceError::NotImplemented(format!(
                "Unimplemented payment method subtype: {payment_method_type:?}"
            ))
            .into()),
        },
        _ => Err(UnifiedConnectorServiceError::NotImplemented(format!(
            "Unimplemented payment method: {payment_method_data:?}"
        ))
        .into()),
    }
}

/// The MIT counterpart of [`build_unified_connector_service_payment_method_for_external_proxy`].
///
/// Emits `ProxyCardDetailsForNetworkTransactionId` rather than `CardProxy`, so UCS substitutes the
/// alias on its recurring charge flow. No CVC: an MIT has no cardholder present.
pub fn build_unified_connector_service_payment_method_for_external_proxy_mit(
    payment_method_data: hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    payment_method_type: Option<PaymentMethodType>,
) -> CustomResult<payments_grpc::PaymentMethod, UnifiedConnectorServiceError> {
    match payment_method_data {
        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Card(
            external_vault_card,
        ) => Ok(payments_grpc::PaymentMethod {
            payment_method: Some(PaymentMethod::ProxyCardDetailsForNetworkTransactionId(
                payments_grpc::ProxyCardDetailsForNetworkTransactionId::foreign_from(
                    *external_vault_card,
                ),
            )),
        }),
        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::VaultToken(_)
        | hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Wallet(_) => {
            Err(UnifiedConnectorServiceError::NotImplemented(format!(
                "Unimplemented payment method subtype: {payment_method_type:?}"
            ))
            .into())
        }
    }
}

pub fn build_unified_connector_service_payment_method_for_external_proxy(
    payment_method_data: hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    payment_method_type: Option<PaymentMethodType>,
) -> CustomResult<payments_grpc::PaymentMethod, UnifiedConnectorServiceError> {
    match payment_method_data {
        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Card(
            external_vault_card,
        ) => {
            let card_network = external_vault_card
                .card_network
                .clone()
                .map(payments_grpc::CardNetwork::foreign_from);
            let card_details = payments_grpc::ProxyCardDetails {
                card_number: Some(external_vault_card.card_number.expose().into()),
                card_exp_month: Some(external_vault_card.card_exp_month.expose().into()),
                card_exp_year: Some(external_vault_card.card_exp_year.expose().into()),
                card_cvc: Some(external_vault_card.card_cvc.expose().into()),
                card_holder_name: external_vault_card.card_holder_name.map(|name| name.expose().into()),
                card_issuer: external_vault_card.card_issuer.clone(),
                card_network: card_network.map(|card_network| card_network.into()),
                card_type: external_vault_card.card_type.clone(),
                bank_code: external_vault_card.bank_code.clone(),
                nick_name: external_vault_card.nick_name.map(|n| n.expose()),
                card_issuing_country_alpha2: external_vault_card.card_issuing_country.clone(),
            };
            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::CardProxy(card_details)),
            })
        }
        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::VaultToken(_) => {
            Err(UnifiedConnectorServiceError::NotImplemented(format!(
                        "Unimplemented payment method subtype: {payment_method_type:?}"
            ))
            .into())
        }
        // A vault-held wallet: the token fields are vault tokens the vault fills into the
        // connector request.
        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Wallet(
            wallet,
        ) => {
            let card_network = |card_network: Option<common_enums::CardNetwork>| {
                card_network.map(|card_network| {
                    payments_grpc::CardNetwork::foreign_from(card_network).into()
                })
            };
            let wallet_proxy = match *wallet {
                hyperswitch_domain_models::payment_method_data::ExternalVaultWallet::ApplePay(
                    apple_pay,
                ) => payments_grpc::wallet_proxy_details::Wallet::ApplePay(
                    payments_grpc::WalletProxyApplePayDetails {
                        application_primary_account_number: Some(
                            apple_pay.application_primary_account_number.expose().into(),
                        ),
                        application_expiration_month: Some(
                            apple_pay.application_expiration_month.expose().into(),
                        ),
                        application_expiration_year: Some(
                            apple_pay.application_expiration_year.expose().into(),
                        ),
                        online_payment_cryptogram: Some(
                            apple_pay.online_payment_cryptogram.expose().into(),
                        ),
                        eci_indicator: apple_pay
                            .eci_indicator
                            .map(|eci_indicator| eci_indicator.expose().into()),
                        device_manufacturer_identifier: apple_pay
                            .device_manufacturer_identifier
                            .map(|device_manufacturer_identifier| {
                                device_manufacturer_identifier.expose().into()
                            }),
                        transaction_identifier: apple_pay.transaction_identifier,
                        card_network: card_network(apple_pay.card_network),
                        last4: apple_pay.last4,
                    },
                ),
                hyperswitch_domain_models::payment_method_data::ExternalVaultWallet::GooglePay(
                    google_pay,
                ) => payments_grpc::wallet_proxy_details::Wallet::GooglePay(
                    payments_grpc::WalletProxyGooglePayDetails {
                        application_primary_account_number: Some(
                            google_pay.application_primary_account_number.expose().into(),
                        ),
                        card_exp_month: Some(google_pay.card_exp_month.expose().into()),
                        card_exp_year: Some(google_pay.card_exp_year.expose().into()),
                        cryptogram: Some(google_pay.cryptogram.expose().into()),
                        eci_indicator: google_pay
                            .eci_indicator
                            .map(|eci_indicator| eci_indicator.expose().into()),
                        auth_method: google_pay
                            .auth_method
                            .map(|auth_method| auth_method.expose().into()),
                        card_network: card_network(google_pay.card_network),
                        last4: google_pay.last4,
                    },
                ),
            };
            Ok(payments_grpc::PaymentMethod {
                payment_method: Some(PaymentMethod::WalletProxy(payments_grpc::WalletProxyDetails {
                    wallet: Some(wallet_proxy),
                })),
            })
        }
    }
}

/// Gets the UCS client from session state
pub(crate) fn get_ucs_client(
    state: &SessionState,
) -> RouterResult<
    &external_services::grpc_client::unified_connector_service::UnifiedConnectorServiceClient,
> {
    state
        .grpc_client
        .unified_connector_service_client
        .as_ref()
        .ok_or_else(|| {
            error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("UCS client is not available")
        })
}

/// Builds auth metadata for flows whose credentials come from application config.
pub fn build_unified_connector_service_auth_metadata_without_mca(
    connector: Connector,
    auth_type: &ConnectorAuthType,
    processor_merchant_id: &id_type::MerchantId,
    metadata: Option<&serde_json::Value>,
) -> CustomResult<ConnectorAuthMetadata, UnifiedConnectorServiceError> {
    let connector_config =
        connector_config::build_connector_config_header(connector, auth_type, metadata, None)
            .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
            .attach_printable("Failed to build connector config header")?
            .map(Secret::new);

    build_connector_auth_metadata(
        connector,
        auth_type,
        processor_merchant_id,
        connector_config,
    )
}

// The UCS proto has no first-class fields for Netcetera-style authentication-connector
// metadata (force_3ds_challenge, results/notification URLs, acquirer details), so these are
// merged into the authentication-connector MCA's metadata JSON and passed through the generic
// `connector_feature_data` string field instead.
#[cfg(feature = "v1")]
pub fn build_connector_feature_data_from_auth_mca(
    merchant_connector_account: &MerchantConnectorAccountType,
    force_3ds_challenge: Option<bool>,
    results_response_notification_url: Option<String>,
    notification_url: Option<Secret<common_utils::types::Url>>,
    acquirer_metadata: Option<serde_json::Value>,
) -> CustomResult<Option<Secret<String>>, UnifiedConnectorServiceError> {
    merchant_connector_account
        .get_metadata()
        .map(|metadata| {
            let mut metadata_value = metadata.expose();
            if let Some(obj) = metadata_value.as_object_mut() {
                if let Some(force) = force_3ds_challenge {
                    obj.insert(
                        "force_3ds_challenge".to_string(),
                        serde_json::Value::Bool(force),
                    );
                }
                if let Some(url) = results_response_notification_url {
                    obj.insert(
                        "results_response_notification_url".to_string(),
                        serde_json::Value::String(url),
                    );
                }
                if let Some(url) = notification_url {
                    obj.insert(
                        "notification_url".to_string(),
                        serde_json::Value::String(url.peek().get_string_repr().to_string()),
                    );
                }
                if let Some(serde_json::Value::Object(acquirer)) = acquirer_metadata {
                    for (key, value) in acquirer {
                        obj.insert(key, value);
                    }
                }
            }
            serde_json::to_string(&metadata_value)
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)
                .attach_printable(
                    "Failed to serialize authentication connector MCA metadata for connector_feature_data",
                )
                .map(Secret::new)
        })
        .transpose()
}

fn as_header_value(value: &Secret<String>) -> Option<Secret<String>> {
    http::HeaderValue::from_str(value.peek())
        .is_ok()
        .then(|| value.clone())
}

pub fn build_unified_connector_service_auth_metadata(
    #[cfg(feature = "v1")] merchant_connector_account: MerchantConnectorAccountType,
    #[cfg(feature = "v2")] merchant_connector_account: MerchantConnectorAccountTypeDetails,
    processor_merchant_id: &id_type::MerchantId,
    connector_name: String,
    connector_account_identifiers: Option<&connector_config::ConnectorAccountIdentifiers>,
) -> CustomResult<ConnectorAuthMetadata, UnifiedConnectorServiceError> {
    #[cfg(feature = "v1")]
    let auth_type: ConnectorAuthType = merchant_connector_account
        .get_connector_account_details()
        .parse_value("ConnectorAuthType")
        .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
        .attach_printable("Failed while parsing value for ConnectorAuthType")?;

    #[cfg(feature = "v2")]
    let auth_type: ConnectorAuthType = merchant_connector_account
        .get_connector_account_details()
        .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
        .attach_printable("Failed to obtain ConnectorAuthType")?;
    let connector = Connector::from_str(&connector_name)
        .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
        .attach_printable_lazy(|| format!("Invalid connector name: {connector_name}"))?;
    // Extract connector metadata from MCA for connector-specific config
    let merchant_account_metadata = merchant_connector_account.get_metadata();
    let merchant_account_metadata_value = merchant_account_metadata
        .as_ref()
        .and_then(|m| serde_json::to_value(m.clone().expose()).ok());
    // Build connector-specific config for supported connectors
    let connector_config = connector_config::build_connector_config_header(
        connector,
        &auth_type,
        merchant_account_metadata_value.as_ref(),
        connector_account_identifiers,
    )
    .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
    .attach_printable("Failed to build connector config header")?
    .map(Secret::new);

    build_connector_auth_metadata(
        connector,
        &auth_type,
        processor_merchant_id,
        connector_config,
    )
}

/// Maps a [`ConnectorAuthType`] onto the credential fields UCS expects.
fn build_connector_auth_metadata(
    connector: Connector,
    auth_type: &ConnectorAuthType,
    processor_merchant_id: &id_type::MerchantId,
    connector_config: Option<Secret<String>>,
) -> CustomResult<ConnectorAuthMetadata, UnifiedConnectorServiceError> {
    let connector_name = connector.to_string();
    let merchant_id = processor_merchant_id.get_string_repr();

    match auth_type {
        ConnectorAuthType::SignatureKey {
            api_key,
            key1,
            api_secret,
        } => Ok(ConnectorAuthMetadata {
            connector_name,
            auth_type: consts::UCS_AUTH_SIGNATURE_KEY.to_string(),
            api_key: Some(api_key.clone()),
            key1: Some(key1.clone()),
            key2: None,
            api_secret: Some(api_secret.clone()),
            auth_key_map: None,
            merchant_id: Secret::new(merchant_id.to_string()),
            connector_config,
        }),
        ConnectorAuthType::BodyKey { api_key, key1 } => Ok(ConnectorAuthMetadata {
            connector_name,
            auth_type: consts::UCS_AUTH_BODY_KEY.to_string(),
            api_key: Some(api_key.clone()),
            key1: Some(key1.clone()),
            key2: None,
            api_secret: None,
            auth_key_map: None,
            merchant_id: Secret::new(merchant_id.to_string()),
            connector_config,
        }),
        ConnectorAuthType::HeaderKey { api_key } => Ok(ConnectorAuthMetadata {
            connector_name,
            auth_type: consts::UCS_AUTH_HEADER_KEY.to_string(),
            api_key: Some(api_key.clone()),
            key1: None,
            key2: None,
            api_secret: None,
            auth_key_map: None,
            merchant_id: Secret::new(merchant_id.to_string()),
            connector_config,
        }),
        ConnectorAuthType::CurrencyAuthKey { auth_key_map } => Ok(ConnectorAuthMetadata {
            connector_name,
            auth_type: consts::UCS_AUTH_CURRENCY_AUTH_KEY.to_string(),
            api_key: None,
            key1: None,
            key2: None,
            api_secret: None,
            auth_key_map: Some(auth_key_map.clone()),
            merchant_id: Secret::new(merchant_id.to_string()),
            connector_config,
        }),
        ConnectorAuthType::MultiAuthKey {
            api_key,
            key1,
            api_secret,
            key2,
        } => Ok(ConnectorAuthMetadata {
            connector_name,
            auth_type: consts::UCS_AUTH_MULTI_KEY.to_string(),
            api_key: as_header_value(api_key),
            key1: as_header_value(key1),
            key2: as_header_value(key2),
            api_secret: as_header_value(api_secret),
            auth_key_map: None,
            merchant_id: Secret::new(merchant_id.to_string()),
            connector_config,
        }),
        ConnectorAuthType::CertificateAuth {
            certificate,
            private_key,
        } => {
            if matches!(connector, Connector::Netcetera) {
                // Netcetera is UCS's one authentication-only, no-key connector: its mTLS cert
                // is presented on the VGS outbound route, not via UCS auth headers, and
                // connector-service explicitly opts it out of the
                // CertificateAuth->ConnectorSpecificConfig conversion (see
                // `ConnectorEnum::Netcetera => Err(...)` in connector-service's
                // router_data.rs), routing it via the `x-auth: no-key` shortcut instead.
                // Sending it as multi-auth-key (like Santander, which does need real cert/key
                // transmitted) makes UCS fail with "Failed to convert legacy auth for
                // connector: netcetera".
                Ok(ConnectorAuthMetadata {
                    connector_name,
                    auth_type: consts::UCS_AUTH_NO_KEY.to_string(),
                    api_key: None,
                    key1: None,
                    key2: None,
                    api_secret: None,
                    auth_key_map: None,
                    merchant_id: Secret::new(merchant_id.to_string()),
                    connector_config: None,
                })
            } else {
                Ok(ConnectorAuthMetadata {
                    connector_name,
                    auth_type: consts::UCS_AUTH_MULTI_KEY.to_string(),
                    api_key: Some(certificate.clone()),
                    key1: Some(private_key.clone()),
                    key2: None,
                    api_secret: None,
                    auth_key_map: None,
                    merchant_id: Secret::new(merchant_id.to_string()),
                    connector_config,
                })
            }
        }
        ConnectorAuthType::TemporaryAuth | ConnectorAuthType::NoKey => {
            Err(UnifiedConnectorServiceError::FailedToObtainAuthType)
                .attach_printable("Unsupported ConnectorAuthType for header injection")
        }
    }
}

pub fn parse_merchant_reference_id(id: &str) -> Option<id_type::PaymentReferenceId> {
    id_type::PaymentReferenceId::from_str(id)
        .inspect_err(|err| {
            logger::warn!(
                error = ?err,
                "Invalid Merchant ReferenceId found"
            )
        })
        .ok()
}

pub fn parse_merchant_payout_reference_id(id: &str) -> Option<id_type::PayoutReferenceId> {
    id_type::PayoutReferenceId::from_str(id)
        .inspect_err(|err| {
            logger::warn!(
                error = ?err,
                "Invalid Merchant Payout ReferenceId found"
            )
        })
        .ok()
}

#[cfg(feature = "v1")]
pub fn build_unified_connector_service_external_vault_proxy_metadata_v1(
    external_vault_merchant_connector_account: MerchantConnectorAccountType,
    connectors: &hyperswitch_domain_models::connector_endpoints::Connectors,
    proxy: &hyperswitch_interfaces::types::Proxy,
) -> CustomResult<String, UnifiedConnectorServiceError> {
    let connector_name = external_vault_merchant_connector_account
        .get_connector_name()
        .ok_or(UnifiedConnectorServiceError::InvalidConnectorName)
        .attach_printable("Connector name not found in MerchantConnectorAccountType")?;

    let external_vault_connector = api_enums::VaultConnectors::try_from(connector_name.clone())
        .map_err(|err| {
            error_stack::report!(UnifiedConnectorServiceError::InvalidConnectorName)
                .attach_printable(format!("Failed to parse Vault connector: {err}"))
        })?;

    let external_vault_proxy_config = match external_vault_connector {
        api_enums::VaultConnectors::Vgs => {
            let external_vault_metadata = external_vault_merchant_connector_account
                .get_metadata()
                .ok_or(UnifiedConnectorServiceError::ParsingFailed)
                .attach_printable("Metadata is required for VGS vault connector")?;

            let external_vault_metadata_parsed: ExternalVaultConnectorMetadata =
                external_vault_metadata
                    .expose()
                    .parse_value("ExternalVaultConnectorMetadata")
                    .change_context(UnifiedConnectorServiceError::ParsingFailed)
                    .attach_printable("Failed to parse external vault connector metadata")?;

            external_services::grpc_client::unified_connector_service::ExternalVaultProxyConfig {
                vault_connector_type:
                    external_services::grpc_client::unified_connector_service::VaultConnectorType::Proxy,
                vault_connector_id: Some("vgs".to_string()),
                metadata: external_services::grpc_client::unified_connector_service::ExternalVaultProxyMetadata::VgsMetadata(
                    external_services::grpc_client::unified_connector_service::VgsMetadata {
                        proxy_url: external_vault_metadata_parsed.proxy_url,
                        certificate: external_vault_metadata_parsed.certificate,
                    },
                ),
            }
        }
        api_enums::VaultConnectors::HyperswitchVault => {
            let base = &connectors.hyperswitch_vault.base_url;
            let vault_endpoint_url = format!("{}/proxy", base)
                .parse::<url::Url>()
                .map(common_utils::types::Url::wrap)
                .change_context(UnifiedConnectorServiceError::ParsingFailed)
                .attach_printable("Failed to parse hyperswitch_vault endpoint URL")?;

            let auth_type: ConnectorAuthType = external_vault_merchant_connector_account
                .get_connector_account_details()
                .parse_value("ConnectorAuthType")
                .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
                .attach_printable("Failed to obtain ConnectorAuthType for HyperswitchVault")?;

            let (api_key, profile_id) = match &auth_type {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    api_secret,
                    ..
                } => (api_key.clone(), api_secret.clone()),
                _ => {
                    return Err(error_stack::report!(
                        UnifiedConnectorServiceError::FailedToObtainAuthType
                    )
                    .attach_printable("HyperswitchVault requires SignatureKey auth type"))
                }
            };

            // HyperswitchVault's egress proxy is a deployment-wide concern (reaching the
            // SaaS vault from a network with no direct internet access), not a per-merchant
            // one like VGS's MITM proxy — so it's sourced from the router's own [proxy]
            // config rather than per-MCA metadata.
            let proxy_url = proxy
                .https_url
                .as_ref()
                .or(proxy.http_url.as_ref())
                .map(|url| {
                    url.parse::<url::Url>()
                        .map(common_utils::types::Url::wrap)
                        .change_context(UnifiedConnectorServiceError::ParsingFailed)
                        .attach_printable("Failed to parse configured proxy URL")
                })
                .transpose()?;

            external_services::grpc_client::unified_connector_service::ExternalVaultProxyConfig {
                vault_connector_type:
                    external_services::grpc_client::unified_connector_service::VaultConnectorType::Transformation,
                vault_connector_id: Some("hyperswitch_vault".to_string()),
                metadata: external_services::grpc_client::unified_connector_service::ExternalVaultProxyMetadata::HyperswitchVaultMetadata(
                    external_services::grpc_client::unified_connector_service::HyperswitchVaultMetadata {
                        vault_endpoint: vault_endpoint_url,
                        vault_auth_data: external_services::grpc_client::unified_connector_service::VaultConnectorAuth {
                            api_key,
                            profile_id,
                        },
                        proxy_url,
                    },
                ),
            }
        }
        api_enums::VaultConnectors::Tokenex => Err(error_stack::report!(
            UnifiedConnectorServiceError::NotImplemented(
                "External vault proxy metadata is not supported for Tokenex".to_string(),
            )
        ))?,
    };

    logger::info!(external_vault_proxy_config = ?external_vault_proxy_config, "Built ExternalVaultProxyConfig (v1)");

    let external_vault_config_bytes = serde_json::to_vec(&external_vault_proxy_config)
        .change_context(UnifiedConnectorServiceError::ParsingFailed)
        .attach_printable("Failed to serialize ExternalVaultProxyConfig to bytes")?;

    Ok(BASE64_ENGINE.encode(&external_vault_config_bytes))
}

#[cfg(feature = "v2")]
pub fn build_unified_connector_service_external_vault_proxy_metadata(
    external_vault_merchant_connector_account: MerchantConnectorAccountTypeDetails,
    connectors: &hyperswitch_domain_models::connector_endpoints::Connectors,
    proxy: &hyperswitch_interfaces::types::Proxy,
) -> CustomResult<String, UnifiedConnectorServiceError> {
    let connector = external_vault_merchant_connector_account.get_connector_name();

    let external_vault_connector =
        api_enums::VaultConnectors::try_from(connector).map_err(|err| {
            error_stack::report!(UnifiedConnectorServiceError::InvalidConnectorName)
                .attach_printable(format!("Failed to parse Vault connector: {err}"))
        })?;

    let external_vault_proxy_config = match external_vault_connector {
        api_enums::VaultConnectors::Vgs => {
            let external_vault_metadata = external_vault_merchant_connector_account
                .get_metadata()
                .ok_or(UnifiedConnectorServiceError::ParsingFailed)
                .attach_printable("Metadata is required for VGS vault connector")?;

            let external_vault_metadata_parsed: ExternalVaultConnectorMetadata =
                external_vault_metadata
                    .expose()
                    .parse_value("ExternalVaultConnectorMetadata")
                    .change_context(UnifiedConnectorServiceError::ParsingFailed)
                    .attach_printable("Failed to parse external vault connector metadata")?;

            external_services::grpc_client::unified_connector_service::ExternalVaultProxyConfig {
                vault_connector_type:
                    external_services::grpc_client::unified_connector_service::VaultConnectorType::Proxy,
                vault_connector_id: Some("vgs".to_string()),
                metadata: external_services::grpc_client::unified_connector_service::ExternalVaultProxyMetadata::VgsMetadata(
                    external_services::grpc_client::unified_connector_service::VgsMetadata {
                        proxy_url: external_vault_metadata_parsed.proxy_url,
                        certificate: external_vault_metadata_parsed.certificate,
                    },
                ),
            }
        }
        api_enums::VaultConnectors::HyperswitchVault => {
            let base = &connectors.hyperswitch_vault.base_url;
            let vault_endpoint_url = format!("{}/proxy", base)
                .parse::<url::Url>()
                .map(common_utils::types::Url::wrap)
                .change_context(UnifiedConnectorServiceError::ParsingFailed)
                .attach_printable("Failed to parse hyperswitch_vault endpoint URL")?;

            let auth_type: ConnectorAuthType = external_vault_merchant_connector_account
                .get_connector_account_details()
                .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
                .attach_printable("Failed to obtain ConnectorAuthType for HyperswitchVault")?;

            let (api_key, profile_id) = match &auth_type {
                ConnectorAuthType::SignatureKey {
                    api_key,
                    api_secret,
                    ..
                } => (api_key.clone(), api_secret.clone()),
                _ => {
                    return Err(error_stack::report!(
                        UnifiedConnectorServiceError::FailedToObtainAuthType
                    )
                    .attach_printable("HyperswitchVault requires SignatureKey auth type"))
                }
            };

            // HyperswitchVault's egress proxy is a deployment-wide concern (reaching the
            // SaaS vault from a network with no direct internet access), not a per-merchant
            // one like VGS's MITM proxy — so it's sourced from the router's own [proxy]
            // config rather than per-MCA metadata.
            let proxy_url = proxy
                .https_url
                .as_ref()
                .or(proxy.http_url.as_ref())
                .map(|url| {
                    url.parse::<url::Url>()
                        .map(common_utils::types::Url::wrap)
                        .change_context(UnifiedConnectorServiceError::ParsingFailed)
                        .attach_printable("Failed to parse configured proxy URL")
                })
                .transpose()?;

            external_services::grpc_client::unified_connector_service::ExternalVaultProxyConfig {
                vault_connector_type:
                    external_services::grpc_client::unified_connector_service::VaultConnectorType::Transformation,
                vault_connector_id: Some("hyperswitch_vault".to_string()),
                metadata: external_services::grpc_client::unified_connector_service::ExternalVaultProxyMetadata::HyperswitchVaultMetadata(
                    external_services::grpc_client::unified_connector_service::HyperswitchVaultMetadata {
                        vault_endpoint: vault_endpoint_url,
                        vault_auth_data: external_services::grpc_client::unified_connector_service::VaultConnectorAuth {
                            api_key,
                            profile_id,
                        },
                        proxy_url,
                    },
                ),
            }
        }
        api_enums::VaultConnectors::Tokenex => Err(error_stack::report!(
            UnifiedConnectorServiceError::NotImplemented(
                "External vault proxy metadata is not supported for Tokenex".to_string(),
            )
        ))?,
    };

    logger::info!(external_vault_proxy_config = ?external_vault_proxy_config, "Built ExternalVaultProxyConfig (v2)");

    let external_vault_config_bytes = serde_json::to_vec(&external_vault_proxy_config)
        .change_context(UnifiedConnectorServiceError::ParsingFailed)
        .attach_printable("Failed to serialize ExternalVaultProxyConfig to bytes")?;

    Ok(BASE64_ENGINE.encode(&external_vault_config_bytes))
}

pub fn handle_unified_connector_service_response_for_payment_authorize(
    response: PaymentServiceAuthorizeResponse,
    prev_status: AttemptStatus,
) -> CustomResult<UcsPaymentAuthorizeResponseData, UnifiedConnectorServiceError> {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response.clone(),
            prev_status,
        ))?;

    let connector_customer_id =
        extract_connector_customer_id_from_ucs_state(response.state.as_ref());
    let connector_response =
        extract_connector_response_from_ucs(response.connector_response.as_ref());

    Ok(UcsPaymentAuthorizeResponseData {
        router_data_response,
        status_code,
        connector_customer_id,
        connector_response,
    })
}

pub fn handle_unified_connector_service_response_for_create_connector_customer(
    response: payments_grpc::CustomerServiceCreateResponse,
) -> CustomResult<(Result<PaymentsResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let connector_customer_result =
        Result::<PaymentsResponseData, ErrorResponse>::foreign_try_from(response)?;

    Ok((connector_customer_result, status_code))
}

/// Convert the UCS pre-risk-check response into Hyperswitch's FRM response shape.
///
/// Same shape as every other UCS handler: a populated `error` becomes
/// `Err(ErrorResponse)` so the gateway surfaces a real connector error rather
/// than a verdict; otherwise the response is a 2xx and carries a decision. A
/// success without a parseable decision is a contract violation, not a verdict
/// to guess at.
pub fn handle_unified_connector_service_response_for_frm_pre_risk_check(
    response: payments_grpc::FrmServicePreRiskCheckResponse,
) -> CustomResult<(Result<FraudCheckResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    if let Some(error_info) = response.error.as_ref() {
        let connector_details = error_info.connector_details.as_ref();
        return Ok((
            Err(ErrorResponse {
                code: connector_details
                    .and_then(|details| details.code.clone())
                    .unwrap_or_else(|| interface_consts::NO_ERROR_CODE.to_string()),
                message: connector_details
                    .and_then(|details| details.message.clone())
                    .unwrap_or_else(|| interface_consts::NO_ERROR_MESSAGE.to_string()),
                reason: connector_details.and_then(|details| details.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: response.frm_transaction_id.clone(),
                connector_response_reference_id: None,
                network_decline_code: None,
                network_advice_code: None,
                network_error_message: None,
                connector_metadata: None,
            }),
            status_code,
        ));
    }

    // `frm_decision()` yields `Unspecified` for both an absent and an unknown
    // value; the mapping treats that as an error.
    let status = transformers::frm_status_from_ucs_decision(response.frm_decision())?;

    Ok((
        Ok(FraudCheckResponseData::TransactionResponse {
            resource_id: response
                .frm_transaction_id
                .clone()
                .map(ResponseId::ConnectorTransactionId)
                .unwrap_or(ResponseId::NoResponseId),
            status,
            connector_metadata: None,
            reason: response.reason.map(serde_json::Value::String),
            score: response.risk_score,
        }),
        status_code,
    ))
}

pub fn handle_unified_connector_service_response_for_payment_create_order(
    response: payments_grpc::PaymentServiceCreateOrderResponse,
    prev_status: AttemptStatus,
) -> UnifiedConnectorServiceCreateOrderResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response,
            prev_status,
        ))?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_payment_post_authenticate(
    response: payments_grpc::PaymentMethodAuthenticationServicePostAuthenticateResponse,
    prev_status: AttemptStatus,
) -> UnifiedConnectorServiceResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response,
            prev_status,
        ))?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_payment_method_tokenize(
    response: payments_grpc::PaymentMethodServiceTokenizeResponse,
) -> CustomResult<(Result<PaymentsResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<PaymentsResponseData, ErrorResponse>::foreign_try_from(response)?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_create_sdk_session_token(
    response: payments_grpc::MerchantAuthenticationServiceCreateClientAuthenticationTokenResponse,
) -> CustomResult<(Result<PaymentsResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<PaymentsResponseData, ErrorResponse>::foreign_try_from(response)?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_payment_incremental_authorization(
    response: payments_grpc::PaymentServiceIncrementalAuthorizationResponse,
) -> CustomResult<(Result<PaymentsResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<PaymentsResponseData, ErrorResponse>::foreign_try_from(response)?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_payment_authenticate(
    response: payments_grpc::PaymentMethodAuthenticationServiceAuthenticateResponse,
    prev_status: AttemptStatus,
) -> UnifiedConnectorServiceResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response,
            prev_status,
        ))?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_payment_pre_authenticate(
    response: payments_grpc::PaymentMethodAuthenticationServicePreAuthenticateResponse,
    prev_status: AttemptStatus,
) -> UnifiedConnectorServiceResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response,
            prev_status,
        ))?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_payment_capture(
    response: payments_grpc::PaymentServiceCaptureResponse,
    prev_status: AttemptStatus,
) -> CustomResult<UcsPaymentCaptureResponseData, UnifiedConnectorServiceError> {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response.clone(),
            prev_status,
        ))?;

    let connector_response =
        extract_connector_response_from_ucs(response.connector_response.as_ref());

    Ok(UcsPaymentCaptureResponseData {
        router_data_response,
        status_code,
        connector_response,
    })
}

pub fn handle_unified_connector_service_response_for_payment_setup_recurring(
    response: payments_grpc::PaymentServiceSetupRecurringResponse,
    prev_status: AttemptStatus,
) -> CustomResult<UcsPaymentSetupRecurringResponseData, UnifiedConnectorServiceError> {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response.clone(),
            prev_status,
        ))?;

    let connector_customer_id =
        extract_connector_customer_id_from_ucs_state(response.state.as_ref());
    let connector_response =
        extract_connector_response_from_ucs(response.connector_response.as_ref());

    Ok(UcsPaymentSetupRecurringResponseData {
        router_data_response,
        status_code,
        connector_customer_id,
        connector_response,
        amount_captured: response.captured_amount,
        minor_amount_captured: response
            .captured_amount
            .map(common_utils::types::MinorUnit::new),
    })
}

pub fn handle_unified_connector_service_response_for_create_session_token(
    response: payments_grpc::MerchantAuthenticationServiceCreateServerSessionAuthenticationTokenResponse,
) -> CustomResult<(Result<PaymentsResponseData, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<PaymentsResponseData, ErrorResponse>::foreign_try_from(response)?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_recurring_payment_charge(
    response: payments_grpc::RecurringPaymentServiceChargeResponse,
    prev_status: AttemptStatus,
) -> CustomResult<UcsRecurringPaymentChargeResponseData, UnifiedConnectorServiceError> {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response.clone(),
            prev_status,
        ))?;

    let connector_customer_id =
        extract_connector_customer_id_from_ucs_state(response.state.as_ref());
    let connector_response =
        extract_connector_response_from_ucs(response.connector_response.as_ref());

    Ok(UcsRecurringPaymentChargeResponseData {
        router_data_response,
        status_code,
        connector_customer_id,
        connector_response,
    })
}

/// Extracts connector_customer_id from UCS state
pub fn extract_connector_customer_id_from_ucs_state(
    ucs_state: Option<&payments_grpc::ConnectorState>,
) -> Option<String> {
    ucs_state.and_then(|state| {
        state
            .connector_customer_id
            .as_ref()
            .map(|id| id.to_string())
    })
}

/// Extracts connector_response from UCS response
pub fn extract_connector_response_from_ucs(
    connector_response: Option<&payments_grpc::ConnectorResponseData>,
) -> Option<hyperswitch_domain_models::router_data::ConnectorResponseData> {
    connector_response.and_then(|data| {
        <hyperswitch_domain_models::router_data::ConnectorResponseData as hyperswitch_interfaces::helpers::ForeignTryFrom<payments_grpc::ConnectorResponseData>>::foreign_try_from(data.clone())
            .map_err(|e| {
                logger::warn!(
                    error=?e,
                    "Failed to deserialize connector_response from UCS"
                );
                e
            })
            .ok()
    })
}

pub fn handle_unified_connector_service_response_for_payment_refund(
    response: payments_grpc::RefundResponse,
    prev_status: common_enums::RefundStatus,
) -> UnifiedConnectorServiceRefundResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response: Result<RefundsResponseData, ErrorResponse> =
        Result::<RefundsResponseData, ErrorResponse>::foreign_try_from((response, prev_status))?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_refund_get(
    response: payments_grpc::RefundResponse,
    prev_status: common_enums::RefundStatus,
) -> UnifiedConnectorServiceRefundResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<RefundsResponseData, ErrorResponse>::foreign_try_from((response, prev_status))?;

    Ok((router_data_response, status_code))
}

pub fn handle_unified_connector_service_response_for_refund_void_post_refund(
    response: payments_grpc::RefundResponse,
) -> UnifiedConnectorServiceRefundVoidPostRefundResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;
    let router_data_response = Result::<RefundsResponseData, ErrorResponse>::foreign_try_from((
        response.clone(),
        common_enums::RefundStatus::Success,
    ))?;
    let status = common_enums::RefundStatus::foreign_try_from((
        response.status(),
        common_enums::RefundStatus::Success,
    ))?;
    let state_metadata = response
        .state_metadata
        .map(|state_metadata| {
            state_metadata
                .expose()
                .parse_struct("UCS refund reverse state metadata")
                .map(common_utils::pii::SecretSerdeValue::new)
        })
        .transpose()
        .change_context(UnifiedConnectorServiceError::ResponseDeserializationFailed)
        .attach_printable("Failed to deserialize UCS refund reverse state metadata")?;
    let error = router_data_response.as_ref().err().cloned();

    Ok((
        RefundReverseUcsResponse {
            state_metadata,
            raw_connector_response: response.raw_connector_response,
            connector_refund_id: response.connector_refund_id,
            status,
            error,
        },
        router_data_response,
        status_code,
    ))
}

impl ForeignTryFrom<payments_grpc::DisputeStatus> for common_enums::DisputeStatus {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(status: payments_grpc::DisputeStatus) -> Result<Self, Self::Error> {
        match status {
            payments_grpc::DisputeStatus::DisputeOpened => Ok(Self::DisputeOpened),
            payments_grpc::DisputeStatus::DisputeExpired => Ok(Self::DisputeExpired),
            payments_grpc::DisputeStatus::DisputeAccepted => Ok(Self::DisputeAccepted),
            payments_grpc::DisputeStatus::DisputeCancelled => Ok(Self::DisputeCancelled),
            payments_grpc::DisputeStatus::DisputeChallenged => Ok(Self::DisputeChallenged),
            payments_grpc::DisputeStatus::DisputeWon => Ok(Self::DisputeWon),
            payments_grpc::DisputeStatus::DisputeLost => Ok(Self::DisputeLost),
            payments_grpc::DisputeStatus::Unspecified => Err(error_stack::Report::new(
                UnifiedConnectorServiceError::ResponseDeserializationFailed,
            )
            .attach_printable("UCS dispute response carried DISPUTE_STATUS_UNSPECIFIED")),
        }
    }
}

/// Builds the router-data error for a UCS dispute response that carries an `ErrorInfo`.
fn build_dispute_error_response(
    error_info: &payments_grpc::ErrorInfo,
    status_code: u16,
) -> Result<ErrorResponse, error_stack::Report<UnifiedConnectorServiceError>> {
    let connector_details = error_info.connector_details.as_ref();
    Ok(ErrorResponse {
        code: connector_details
            .and_then(|details| details.code.clone())
            .ok_or(
                error_stack::Report::new(
                    UnifiedConnectorServiceError::ResponseDeserializationFailed,
                )
                .attach_printable("Missing error code in UCS dispute response ErrorInfo"),
            )?,
        message: connector_details
            .and_then(|details| details.message.clone())
            .ok_or(
                error_stack::Report::new(
                    UnifiedConnectorServiceError::ResponseDeserializationFailed,
                )
                .attach_printable("Missing error message in UCS dispute response ErrorInfo"),
            )?,
        reason: connector_details.and_then(|details| details.reason.clone()),
        status_code,
        attempt_status: None,
        connector_transaction_id: None,
        connector_response_reference_id: None,
        network_decline_code: None,
        network_advice_code: None,
        network_error_message: None,
        connector_metadata: None,
    })
}

/// Return type of the shared UCS dispute response handler.
type UnifiedConnectorServiceDisputeResult = CustomResult<
    (
        Result<(common_enums::DisputeStatus, Option<String>), ErrorResponse>,
        u16,
    ),
    UnifiedConnectorServiceError,
>;

/// Shared shape of the three dispute responses: (dispute_status, connector_status) or error.
fn handle_unified_connector_service_dispute_response(
    error: Option<&payments_grpc::ErrorInfo>,
    dispute_status: payments_grpc::DisputeStatus,
    connector_status_code: Option<String>,
    grpc_status_code: u32,
) -> UnifiedConnectorServiceDisputeResult {
    let status_code = transformers::convert_connector_service_status_code(grpc_status_code)?;
    let response = match error {
        Some(error_info) => Err(build_dispute_error_response(error_info, status_code)?),
        None => Ok((
            common_enums::DisputeStatus::foreign_try_from(dispute_status)?,
            connector_status_code,
        )),
    };
    Ok((response, status_code))
}

pub fn handle_unified_connector_service_response_for_dispute_accept(
    response: payments_grpc::DisputeServiceAcceptResponse,
) -> CustomResult<(Result<AcceptDisputeResponse, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let dispute_status = response.dispute_status();
    let (router_data_response, status_code) = handle_unified_connector_service_dispute_response(
        response.error.as_ref(),
        dispute_status,
        response.connector_status_code,
        response.status_code,
    )?;
    Ok((
        router_data_response.map(|(dispute_status, connector_status)| AcceptDisputeResponse {
            dispute_status,
            connector_status,
        }),
        status_code,
    ))
}

pub fn handle_unified_connector_service_response_for_dispute_submit_evidence(
    response: payments_grpc::DisputeServiceSubmitEvidenceResponse,
) -> CustomResult<(Result<SubmitEvidenceResponse, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let dispute_status = response.dispute_status();
    let (router_data_response, status_code) = handle_unified_connector_service_dispute_response(
        response.error.as_ref(),
        dispute_status,
        response.connector_status_code,
        response.status_code,
    )?;
    Ok((
        router_data_response.map(
            |(dispute_status, connector_status)| SubmitEvidenceResponse {
                dispute_status,
                connector_status,
            },
        ),
        status_code,
    ))
}

pub fn handle_unified_connector_service_response_for_dispute_defend(
    response: payments_grpc::DisputeServiceDefendResponse,
) -> CustomResult<(Result<DefendDisputeResponse, ErrorResponse>, u16), UnifiedConnectorServiceError>
{
    let dispute_status = response.dispute_status();
    let (router_data_response, status_code) = handle_unified_connector_service_dispute_response(
        response.error.as_ref(),
        dispute_status,
        response.connector_status_code,
        response.status_code,
    )?;
    Ok((
        router_data_response.map(|(dispute_status, connector_status)| DefendDisputeResponse {
            dispute_status,
            connector_status,
        }),
        status_code,
    ))
}

pub fn handle_unified_connector_service_response_for_payment_cancel(
    response: payments_grpc::PaymentServiceVoidResponse,
    prev_status: AttemptStatus,
) -> UnifiedConnectorServiceResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response,
            prev_status,
        ))?;

    Ok((router_data_response, status_code))
}

/// Handles the unified connector service response for payment post capture void
pub fn handle_unified_connector_service_response_for_payment_post_capture_void(
    response: payments_grpc::PaymentServiceReverseResponse,
    prev_status: AttemptStatus,
) -> UnifiedConnectorServiceResult {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let router_data_response =
        Result::<(PaymentsResponseData, AttemptStatus), ErrorResponse>::foreign_try_from((
            response,
            prev_status,
        ))?;

    Ok((router_data_response, status_code))
}

/// Handles the unified connector service response for create access token
pub fn handle_unified_connector_service_response_for_create_access_token(
    response: payments_grpc::MerchantAuthenticationServiceCreateServerAuthenticationTokenResponse,
) -> CustomResult<(Result<AccessToken, ErrorResponse>, u16), UnifiedConnectorServiceError> {
    let status_code = transformers::convert_connector_service_status_code(response.status_code)?;

    let access_token_result = Result::<AccessToken, ErrorResponse>::foreign_try_from(response)?;

    Ok((access_token_result, status_code))
}

/// Handle UCS payout create response and transform it to router data format
impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceCreateResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutCreateResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceCreateResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceTransferResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutTransferResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceTransferResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutMethodEligibilityResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutEligibilityResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutMethodEligibilityResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response, prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceGetResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutGetResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceGetResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceVoidResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutVoidResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceVoidResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceStageResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutStageResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceStageResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceCreateRecipientResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutCreateRecipientResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceCreateRecipientResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

impl
    ForeignTryFrom<(
        payments_grpc::PayoutServiceEnrollDisburseAccountResponse,
        common_enums::PayoutStatus,
    )> for crate::types::UcsPayoutEnrollDisburseAccountResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: (
            payments_grpc::PayoutServiceEnrollDisburseAccountResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let (response, prev_status) = value;

        let status_code =
            transformers::convert_connector_service_status_code(response.status_code)?;

        let router_data_response = Result::<PayoutsResponseData, ErrorResponse>::foreign_try_from(
            (response.clone(), prev_status),
        )?;

        Ok(Self {
            router_data_response,
            status_code,
        })
    }
}

pub fn build_webhook_secrets_from_merchant_connector_account(
    #[cfg(feature = "v1")] merchant_connector_account: &MerchantConnectorAccountType,
    #[cfg(feature = "v2")] merchant_connector_account: &MerchantConnectorAccountTypeDetails,
) -> CustomResult<Option<payments_grpc::WebhookSecrets>, UnifiedConnectorServiceError> {
    // Extract webhook credentials from merchant connector account
    // This depends on how webhook secrets are stored in the merchant connector account

    #[cfg(feature = "v1")]
    let webhook_details = merchant_connector_account
        .get_webhook_details()
        .map_err(|_| UnifiedConnectorServiceError::FailedToObtainAuthType)?;

    #[cfg(feature = "v2")]
    let webhook_details = match merchant_connector_account {
        MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(mca) => {
            mca.connector_webhook_details.as_ref()
        }
        MerchantConnectorAccountTypeDetails::MerchantConnectorDetails(_) => None,
    };

    match webhook_details {
        Some(details) => {
            // Parse the webhook details JSON to extract secrets
            let webhook_details: admin::MerchantConnectorWebhookDetails = details
                .clone()
                .parse_value("MerchantConnectorWebhookDetails")
                .change_context(UnifiedConnectorServiceError::FailedToObtainAuthType)
                .attach_printable("Failed to parse MerchantConnectorWebhookDetails")?;

            webhook_details
                .validate()
                .map_err(|_| UnifiedConnectorServiceError::FailedToObtainAuthType)
                .attach_printable("MerchantConnectorWebhookDetails contains a blank secret")?;

            // Build gRPC WebhookSecrets from parsed details
            Ok(Some(payments_grpc::WebhookSecrets {
                secret: webhook_details.merchant_secret.expose().to_string(),
                additional_secret: webhook_details
                    .additional_secret
                    .map(|secret| secret.expose().to_string()),
            }))
        }
        None => Ok(None),
    }
}

fn redact_dispute_evidence_for_logging(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, field) in fields {
                if matches!(
                    key.as_str(),
                    "file_content" | "fileContent" | "text_content" | "textContent"
                ) {
                    *field = serde_json::Value::String("[REDACTED]".to_string());
                } else {
                    redact_dispute_evidence_for_logging(field);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_dispute_evidence_for_logging(item);
            }
        }
        _ => {}
    }
}

/// Emit the connector event for a Hyperswitch -> UCS gRPC call, tagged
/// `destination = unified_connector_service` (same `connector_events` stream as a direct call).
#[allow(clippy::too_many_arguments)]
fn emit_ucs_connector_event(
    state: &SessionState,
    flow_type: &'static str,
    connector_name: String,
    payment_id: String,
    merchant_id: id_type::MerchantId,
    refund_id: Option<String>,
    dispute_id: Option<String>,
    payout_id: Option<String>,
    grpc_request_body: serde_json::Value,
    status_code: u16,
    response_body: Option<serde_json::Value>,
    external_latency: u128,
    execution_mode: ExecutionMode,
) {
    let mut connector_event = ConnectorEvent::new(
        state.tenant.tenant_id.clone(),
        connector_name,
        flow_type,
        grpc_request_body,
        "grpc://unified-connector-service".to_string(),
        Method::Post,
        payment_id,
        merchant_id,
        state.request_id.as_ref(),
        external_latency,
        refund_id,
        dispute_id,
        payout_id,
        status_code,
        common_enums::EventDestination::UnifiedConnectorService,
        common_enums::EventExecutionMode::from(execution_mode),
    );

    if let Some(body) = response_body {
        match status_code {
            400..=599 => connector_event.set_error_response_body(&body),
            _ => connector_event.set_response_body(&body),
        }
    }

    state.event_handler.log_event(&connector_event);
}

/// UCS Event Logging Wrapper Function
/// This function wraps UCS calls with comprehensive event logging.
/// It logs the actual gRPC request/response data, timing, and error information.
#[instrument(skip_all, fields(connector_name, flow_type, payment_id))]
pub async fn ucs_logging_wrapper<T, F, Fut, Req, Resp, GrpcReq, GrpcResp, FlowOutput>(
    router_data: RouterData<T, Req, Resp>,
    state: &SessionState,
    grpc_request: GrpcReq,
    grpc_header_builder: external_services::grpc_client::GrpcHeadersUcsBuilderFinal,
    rollout_settings: kill_switch::RolloutSettings,
    handler: F,
) -> RouterResult<(RouterData<T, Req, Resp>, FlowOutput)>
where
    T: std::fmt::Debug + Clone + Send + 'static,
    Req: std::fmt::Debug + Clone + Send + Sync + 'static,
    Resp: std::fmt::Debug + Clone + Send + Sync + 'static,
    GrpcReq: serde::Serialize,
    GrpcResp: serde::Serialize,
    FlowOutput: Default,
    F: FnOnce(
            RouterData<T, Req, Resp>,
            GrpcReq,
            external_services::grpc_client::GrpcHeadersUcs,
        ) -> Fut
        + Send,
    Fut: std::future::Future<
            Output = CustomResult<
                (RouterData<T, Req, Resp>, FlowOutput, GrpcResp),
                UnifiedConnectorServiceError,
            >,
        > + Send,
{
    tracing::Span::current().record("connector_name", &router_data.connector);
    tracing::Span::current().record("flow_type", std::any::type_name::<T>());
    tracing::Span::current().record("payment_id", &router_data.payment_id);

    // Capture request data for logging
    let connector_name = router_data.connector.clone();
    let payment_id = router_data.payment_id.clone();
    let merchant_id = router_data.merchant_id.clone();
    let refund_id = router_data.refund_id.clone();
    let dispute_id = router_data.dispute_id.clone();
    let payout_id = router_data.payout_id.clone();
    let payment_method = router_data.payment_method;
    let payment_method_type = router_data.payment_method_type;
    // Clone router_data before handler consumes it, so we can use it if the handler
    // returns a ConnectorError (which we convert to Ok(router_data) with Err(ErrorResponse))
    let router_data_clone = router_data.clone();
    let grpc_header = grpc_header_builder.build();
    // Log the actual gRPC request with masking
    let mut grpc_request_body = hyperswitch_masking::masked_serialize(&grpc_request)
        .unwrap_or_else(|_| serde_json::json!({"error": "failed_to_serialize_grpc_request"}));
    redact_dispute_evidence_for_logging(&mut grpc_request_body);

    // Update connector call count metrics for UCS operations
    crate::routes::metrics::CONNECTOR_CALL_COUNT.add(
        1,
        router_env::metric_attributes!(
            ("connector", connector_name.clone()),
            (
                "flow",
                std::any::type_name::<T>()
                    .split("::")
                    .last()
                    .unwrap_or_default()
            ),
        ),
    );

    // Execute UCS function and measure timing
    // Box::pin the handler to reduce the monomorphized future size and prevent stack overflow
    let start_time = Instant::now();
    let result = Box::pin(handler(router_data, grpc_request, grpc_header)).await;
    let external_latency = common_utils::elapsed::millis_since(start_time);

    // Create and emit connector event after UCS call
    let (status_code, response_body, router_result) = match result {
        Ok((updated_router_data, flow_output, grpc_response)) => {
            // Every handler sets this from the UCS response, so `None` here means a handler
            // forgot. Record 0 — UCS's own value for "no HTTP status" and already present in
            // connector_events — rather than a fabricated 200 that reads as success.
            let status = updated_router_data.connector_http_status_code.unwrap_or(0);

            // UCS answered gRPC OK with a connector 2xx and the connector still refused
            // the payment. Counted against `connector_decline_threshold`, so it is a
            // no-op unless the scope sets one.
            if updated_router_data.response.is_err() {
                if let Ok(flow_name) = get_flow_name::<T>() {
                    kill_switch::record_decline(
                        state,
                        kill_switch::UcsFailureContext {
                            merchant_id: merchant_id.get_string_repr(),
                            connector_name: &connector_name,
                            flow_name: &flow_name,
                            payment_id: &payment_id,
                            payment_method,
                            payment_method_type,
                        },
                        rollout_settings.clone(),
                    )
                    .await;
                }
            }

            // Log the actual gRPC response with masking
            let grpc_response_body = hyperswitch_masking::masked_serialize(&grpc_response)
                .unwrap_or_else(
                    |_| serde_json::json!({"error": "failed_to_serialize_grpc_response"}),
                );

            (
                status,
                Some(grpc_response_body),
                Ok((updated_router_data, flow_output)),
            )
        }
        Err(error) => {
            // Check if this is a connector error (4xx/5xx from connector via UCS).
            // Convert it to Ok(router_data) with response = Err(ErrorResponse) so the
            // caller sees a proper error response instead of a raw UCS error.
            if let UnifiedConnectorServiceError::ConnectorError(inner) = error.current_context() {
                // Fire kill switch for connector errors
                if let Ok(flow_name) = get_flow_name::<T>() {
                    kill_switch::check_record_failure(
                        state,
                        kill_switch::UcsFailureContext {
                            merchant_id: merchant_id.get_string_repr(),
                            connector_name: &connector_name,
                            flow_name: &flow_name,
                            payment_id: &payment_id,
                            payment_method,
                            payment_method_type,
                        },
                        rollout_settings.clone(),
                        error.current_context(),
                    )
                    .await;
                }

                let status_code = inner.status_code;
                let mut router_data = router_data_clone;
                router_data.response = Err(inner.as_ref().into());
                router_data.connector_http_status_code = Some(status_code);

                let error_body = serde_json::json!({
                    "error": error.to_string(),
                    "error_type": "connector_error"
                });

                (
                    status_code,
                    Some(error_body),
                    Ok((router_data, FlowOutput::default())),
                )
            } else {
                // Update error metrics for UCS calls
                crate::routes::metrics::CONNECTOR_ERROR_RESPONSE_COUNT.add(
                    1,
                    router_env::metric_attributes!(("connector", connector_name.clone(),)),
                );

                // Fire kill switch for non-connector UCS errors
                match get_flow_name::<T>() {
                    Ok(flow_name) => {
                        kill_switch::check_record_failure(
                            state,
                            kill_switch::UcsFailureContext {
                                merchant_id: merchant_id.get_string_repr(),
                                connector_name: &connector_name,
                                flow_name: &flow_name,
                                payment_id: &payment_id,
                                payment_method,
                                payment_method_type,
                            },
                            rollout_settings.clone(),
                            error.current_context(),
                        )
                        .await;
                    }
                    Err(flow_name_error) => logger::error!(
                        ?flow_name_error,
                        connector = %connector_name,
                        "ucs_kill_switch: could not resolve the flow name, failure not classified"
                    ),
                }

                let mut error_body = serde_json::json!({
                    "error": error.to_string(),
                    "error_type": "ucs_call_failed"
                });
                // The status was produced by the router's own transport rather than returned by
                // UCS. The root cause goes on the connector event, which is merchant visible, and
                // the full source chain goes to the log below. The chain carries the HTTP/2 reason
                // and initiator, which distinguishes a request that was never written from a
                // stream that failed after UCS had already processed it.
                if let Some(transport) = error.current_context().transport_failure() {
                    if let Some(body) = error_body.as_object_mut() {
                        body.insert(
                            "transport_error".to_string(),
                            serde_json::Value::from(transport.root_cause.clone()),
                        );
                    }
                    logger::error!(
                        transport_error_chain = %transport.source_chain,
                        "ucs_call_failed: gRPC transport failure toward UCS"
                    );
                }
                let api_error: errors::ApiErrorResponse = error.current_context().switch();
                (
                    api_error.status_code().as_u16(),
                    Some(error_body),
                    Err(error.change_context(api_error)),
                )
            }
        }
    };

    emit_ucs_connector_event(
        state,
        std::any::type_name::<T>(),
        connector_name,
        payment_id,
        merchant_id,
        refund_id,
        dispute_id,
        payout_id,
        grpc_request_body,
        status_code,
        response_body,
        external_latency,
        rollout_settings.execution_mode,
    );

    // Set external latency on router data
    router_result.map(|mut router_data| {
        router_data.0.external_latency =
            Some(router_data.0.external_latency.unwrap_or(0) + external_latency);
        router_data
    })
}

/// new UCS Event Logging Wrapper Function with UCS error response
/// This function wraps UCS calls with comprehensive event logging.
/// It logs the actual gRPC request/response data, timing, and error information.
#[instrument(skip_all, fields(connector_name, flow_type, payment_id))]
pub async fn ucs_logging_wrapper_granular<T, F, Fut, Req, Resp, GrpcReq, FlowOutput, GrpcResp>(
    router_data: RouterData<T, Req, Resp>,
    state: &SessionState,
    grpc_request: GrpcReq,
    grpc_header_builder: external_services::grpc_client::GrpcHeadersUcsBuilderFinal,
    rollout_settings: kill_switch::RolloutSettings,
    handler: F,
) -> CustomResult<(RouterData<T, Req, Resp>, FlowOutput), UnifiedConnectorServiceError>
where
    T: std::fmt::Debug + Clone + Send + 'static,
    Req: std::fmt::Debug + Clone + Send + Sync + 'static,
    Resp: std::fmt::Debug + Clone + Send + Sync + 'static,
    GrpcReq: serde::Serialize,
    GrpcResp: serde::Serialize,
    F: FnOnce(
            RouterData<T, Req, Resp>,
            GrpcReq,
            external_services::grpc_client::GrpcHeadersUcs,
        ) -> Fut
        + Send,
    FlowOutput: Default,
    Fut: std::future::Future<
            Output = CustomResult<
                (RouterData<T, Req, Resp>, FlowOutput, GrpcResp),
                UnifiedConnectorServiceError,
            >,
        > + Send,
{
    tracing::Span::current().record("connector_name", &router_data.connector);
    tracing::Span::current().record("flow_type", std::any::type_name::<T>());
    tracing::Span::current().record("payment_id", &router_data.payment_id);

    // Capture request data for logging
    let connector_name = router_data.connector.clone();
    let payment_id = router_data.payment_id.clone();
    let merchant_id = router_data.merchant_id.clone();
    let refund_id = router_data.refund_id.clone();
    let dispute_id = router_data.dispute_id.clone();
    let payout_id = router_data.payout_id.clone();
    let payment_method = router_data.payment_method;
    let payment_method_type = router_data.payment_method_type;
    let grpc_header = grpc_header_builder.build();
    // Log the actual gRPC request with masking
    let mut grpc_request_body = hyperswitch_masking::masked_serialize(&grpc_request)
        .unwrap_or_else(|_| serde_json::json!({"error": "failed_to_serialize_grpc_request"}));
    redact_dispute_evidence_for_logging(&mut grpc_request_body);

    // Update connector call count metrics for UCS operations
    crate::routes::metrics::CONNECTOR_CALL_COUNT.add(
        1,
        router_env::metric_attributes!(
            ("connector", connector_name.clone()),
            (
                "flow",
                std::any::type_name::<T>()
                    .split("::")
                    .last()
                    .unwrap_or_default()
            ),
        ),
    );

    // Clone router_data before handler consumes it, so we can use it if the handler
    // returns a ConnectorError (which we convert to Ok(router_data) with Err(ErrorResponse))
    let router_data_clone = router_data.clone();

    // Execute UCS function and measure timing
    // Box::pin the handler to reduce the monomorphized future size and prevent stack overflow
    let start_time = Instant::now();
    let result = Box::pin(handler(router_data, grpc_request, grpc_header)).await;
    let external_latency = common_utils::elapsed::millis_since(start_time);

    // Create and emit connector event after UCS call
    let (status_code, response_body, router_result) = match result {
        Ok((updated_router_data, flow_output, grpc_response)) => {
            // Every handler sets this from the UCS response, so `None` here means a handler
            // forgot. Record 0 — UCS's own value for "no HTTP status" and already present in
            // connector_events — rather than a fabricated 200 that reads as success.
            let status = updated_router_data.connector_http_status_code.unwrap_or(0);

            // UCS answered gRPC OK with a connector 2xx and the connector still refused
            // the payment. Counted against `connector_decline_threshold`, so it is a
            // no-op unless the scope sets one.
            if updated_router_data.response.is_err() {
                if let Ok(flow_name) = get_flow_name::<T>() {
                    kill_switch::record_decline(
                        state,
                        kill_switch::UcsFailureContext {
                            merchant_id: merchant_id.get_string_repr(),
                            connector_name: &connector_name,
                            flow_name: &flow_name,
                            payment_id: &payment_id,
                            payment_method,
                            payment_method_type,
                        },
                        rollout_settings.clone(),
                    )
                    .await;
                }
            }

            // Log the actual gRPC response
            let grpc_response_body = hyperswitch_masking::masked_serialize(&grpc_response)
                .unwrap_or_else(
                    |_| serde_json::json!({"error": "failed_to_serialize_grpc_response"}),
                );

            (
                status,
                Some(grpc_response_body),
                Ok((updated_router_data, flow_output)),
            )
        }
        Err(error) => {
            // Check if this is a connector error (4xx/5xx from connector via UCS).
            // Convert it to Ok(router_data) with response = Err(ErrorResponse) so the
            // caller sees a proper error response instead of a raw UCS error.
            if let UnifiedConnectorServiceError::ConnectorError(inner) = error.current_context() {
                // Fire kill switch for connector errors
                if let Ok(flow_name) = get_flow_name::<T>() {
                    kill_switch::check_record_failure(
                        state,
                        kill_switch::UcsFailureContext {
                            merchant_id: merchant_id.get_string_repr(),
                            connector_name: &connector_name,
                            flow_name: &flow_name,
                            payment_id: &payment_id,
                            payment_method,
                            payment_method_type,
                        },
                        rollout_settings.clone(),
                        error.current_context(),
                    )
                    .await;
                }

                let status_code = inner.status_code;
                let mut router_data = router_data_clone;
                router_data.response = Err(inner.as_ref().into());
                router_data.connector_http_status_code = Some(status_code);

                let error_body = serde_json::json!({
                    "error": error.to_string(),
                    "error_type": "connector_error"
                });

                (
                    status_code,
                    Some(error_body),
                    Ok((router_data, FlowOutput::default())),
                )
            } else {
                // Update error metrics for UCS calls
                crate::routes::metrics::CONNECTOR_ERROR_RESPONSE_COUNT.add(
                    1,
                    router_env::metric_attributes!(("connector", connector_name.clone(),)),
                );

                // Every payment and payout gateway funnels through here with the UCS error still
                // typed, so this is the one place the kill switch has to observe.
                match get_flow_name::<T>() {
                    Ok(flow_name) => {
                        kill_switch::check_record_failure(
                            state,
                            kill_switch::UcsFailureContext {
                                merchant_id: merchant_id.get_string_repr(),
                                connector_name: &connector_name,
                                flow_name: &flow_name,
                                payment_id: &payment_id,
                                payment_method,
                                payment_method_type,
                            },
                            rollout_settings.clone(),
                            error.current_context(),
                        )
                        .await;
                    }
                    // Never expected, but skipping here would disable the kill switch for this flow
                    // without saying so.
                    Err(flow_name_error) => logger::error!(
                        ?flow_name_error,
                        connector = %connector_name,
                        "ucs_kill_switch: could not resolve the flow name, failure not classified"
                    ),
                }

                let mut error_body = serde_json::json!({
                    "error": error.to_string(),
                    "error_type": "ucs_call_failed"
                });
                // The status was produced by the router's own transport rather than returned by
                // UCS. The root cause goes on the connector event, which is merchant visible, and
                // the full source chain goes to the log below. The chain carries the HTTP/2 reason
                // and initiator, which distinguishes a request that was never written from a
                // stream that failed after UCS had already processed it.
                if let Some(transport) = error.current_context().transport_failure() {
                    if let Some(body) = error_body.as_object_mut() {
                        body.insert(
                            "transport_error".to_string(),
                            serde_json::Value::from(transport.root_cause.clone()),
                        );
                    }
                    logger::error!(
                        transport_error_chain = %transport.source_chain,
                        "ucs_call_failed: gRPC transport failure toward UCS"
                    );
                }
                (
                    error.current_context().http_status(),
                    Some(error_body),
                    Err(error),
                )
            }
        }
    };

    emit_ucs_connector_event(
        state,
        std::any::type_name::<T>(),
        connector_name,
        payment_id,
        merchant_id,
        refund_id,
        dispute_id,
        payout_id,
        grpc_request_body,
        status_code,
        response_body,
        external_latency,
        rollout_settings.execution_mode,
    );

    // Set external latency on router data
    router_result.map(|mut router_data| {
        router_data.0.external_latency =
            Some(router_data.0.external_latency.unwrap_or(0) + external_latency);
        router_data
    })
}

/// UCS wrapper for webhook flows. It centralizes header building and handler
/// invocation plus masked request/response logging, and takes no
/// `RouterData` — incoming webhooks don't have one at the UCS call site. `flow` is
/// the gRPC method label (e.g. `"EventServiceParseEvent"`).
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all, fields(connector_name, flow_type))]
pub async fn ucs_webhook_logging_wrapper<F, Fut, GrpcReq, GrpcResp>(
    _state: &SessionState,
    connector_name: String,
    flow: &'static str,
    grpc_request: GrpcReq,
    grpc_header_builder: external_services::grpc_client::GrpcHeadersUcsBuilderFinal,
    handler: F,
) -> RouterResult<GrpcResp>
where
    GrpcReq: serde::Serialize,
    GrpcResp: serde::Serialize,
    F: FnOnce(GrpcReq, external_services::grpc_client::GrpcHeadersUcs) -> Fut + Send,
    Fut: std::future::Future<Output = RouterResult<GrpcResp>> + Send,
{
    tracing::Span::current().record("connector_name", &connector_name);
    tracing::Span::current().record("flow_type", flow);

    let grpc_header = grpc_header_builder.build();
    let grpc_request_body =
        hyperswitch_masking::masked_serialize(&grpc_request).unwrap_or_else(|error| {
            logger::warn!(
                ?error,
                "Failed to mask-serialize UCS webhook gRPC request for logging"
            );
            serde_json::json!({"error": "failed_to_serialize_grpc_request"})
        });
    logger::info!(
        flow,
        ucs_webhook_grpc_request = ?grpc_request_body,
        "UCS webhook gRPC request"
    );

    let start_time = Instant::now();
    let result = handler(grpc_request, grpc_header).await;
    let external_latency = common_utils::elapsed::millis_since(start_time);

    match result {
        Ok(grpc_response) => {
            let grpc_response_body = hyperswitch_masking::masked_serialize(&grpc_response)
                .unwrap_or_else(|error| {
                    logger::warn!(
                        ?error,
                        "Failed to mask-serialize UCS webhook gRPC response for logging"
                    );
                    serde_json::json!({"error": "failed_to_serialize_grpc_response"})
                });
            logger::info!(
                flow,
                external_latency,
                ucs_webhook_grpc_response = ?grpc_response_body,
                "UCS webhook gRPC response"
            );
            Ok(grpc_response)
        }
        Err(error) => {
            logger::warn!(
                flow,
                external_latency,
                ?error,
                "UCS webhook gRPC call failed"
            );
            Err(error)
        }
    }
}

// ============================================================================
// REFUND UCS FUNCTIONS
// ============================================================================

/// Execute UCS refund request using PaymentService.Refund gRPC method
#[instrument(skip_all)]
pub async fn call_unified_connector_service_for_refund_execute(
    state: &SessionState,
    processor: &Processor,
    router_data: RouterData<refunds::Execute, RefundsData, RefundsResponseData>,
    rollout_settings: kill_switch::RolloutSettings,
    #[cfg(feature = "v1")] merchant_connector_account: MerchantConnectorAccountType,
    #[cfg(feature = "v2")] merchant_connector_account: MerchantConnectorAccountTypeDetails,
) -> RouterResult<RouterData<refunds::Execute, RefundsData, RefundsResponseData>> {
    // Get UCS client
    let ucs_client = get_ucs_client(state)?;

    // Build auth metadata using standard UCS function
    let connector_auth_metadata = build_unified_connector_service_auth_metadata(
        merchant_connector_account,
        processor.get_account().get_id(),
        router_data.connector.clone(),
        None,
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to build UCS auth metadata for refund execute")?;

    let settlement = multi_currency_processing::resolve_operation_multi_currency_processing(
        &router_data.connector,
        router_data.request.payment_feature_metadata.as_ref(),
        router_data
            .request
            .feature_metadata
            .as_ref()
            .and_then(|metadata| metadata.multi_currency_processing.as_ref()),
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Invalid MCP data for UCS refund dispatch")?;

    // Transform router data to UCS refund request
    let ucs_refund_request =
        payments_grpc::PaymentServiceRefundRequest::foreign_try_from((&router_data, settlement))
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to transform router data to UCS refund request")?;

    // Build gRPC headers
    // Use merchant_id as profile_id fallback since RouterData doesn't have profile_id field
    let merchant_id = processor.get_account().get_id().clone();
    let profile_id = id_type::ProfileId::from_str(merchant_id.get_string_repr())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to convert merchant_id to profile_id for UCS refund")?;
    let lineage_ids = LineageIds::new(merchant_id, profile_id);
    let merchant_reference_id =
        id_type::PaymentReferenceId::from_str(router_data.payment_id.as_str())
            .inspect_err(|err| logger::warn!(error=?err, "Invalid PaymentId for UCS reference id"))
            .ok()
            .map(ucs_types::UcsReferenceId::Payment);
    let resource_id = router_data
        .refund_id
        .as_ref()
        .and_then(|refund_id| {
            id_type::RefundReferenceId::try_from(Cow::Owned(refund_id.to_string()))
                .inspect_err(
                    |err| logger::warn!(error=?err, "Invalid RefundId for UCS resource id"),
                )
                .ok()
        })
        .map(ucs_types::UcsResourceId::Refund);
    let grpc_header_builder = state
        .get_grpc_headers_ucs(rollout_settings.execution_mode)
        .payment_method(Some(router_data.payment_method))
        .payment_method_type(router_data.payment_method_type)
        .lineage_ids(lineage_ids)
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(merchant_reference_id)
        .resource_id(resource_id);

    let prev_refund_status = router_data.request.refund_status;

    // Make UCS refund call with logging wrapper
    Box::pin(ucs_logging_wrapper(
        router_data,
        state,
        ucs_refund_request,
        grpc_header_builder,
        rollout_settings.clone(),
        |mut router_data, grpc_request, grpc_headers| async move {
            // Call UCS payment_refund method
            // UCS connector errors are handled by the wrapper — see `ucs_logging_wrapper`.
            let response = ucs_client
                .payment_refund(grpc_request, connector_auth_metadata, grpc_headers)
                .await
                .attach_printable("UCS refund execution failed")?;

            let grpc_response = response.into_inner();

            // Transform UCS response back to RouterData
            let (refund_response_data, status_code) =
                handle_unified_connector_service_response_for_payment_refund(
                    grpc_response.clone(),
                    prev_refund_status,
                )
                .attach_printable("Failed to transform UCS refund response")?;

            router_data.response = refund_response_data;
            router_data.connector_http_status_code = Some(status_code);

            Ok((router_data, (), grpc_response))
        },
    ))
    .await
    .map(|(router_data, _flow_response)| router_data)
}

/// Execute UCS refund sync request using RefundService.Get gRPC method
#[instrument(skip_all)]
pub async fn call_unified_connector_service_for_refund_sync(
    state: &SessionState,
    processor: &Processor,
    router_data: RouterData<refunds::RSync, RefundsData, RefundsResponseData>,
    rollout_settings: kill_switch::RolloutSettings,
    #[cfg(feature = "v1")] merchant_connector_account: MerchantConnectorAccountType,
    #[cfg(feature = "v2")] merchant_connector_account: MerchantConnectorAccountTypeDetails,
) -> RouterResult<RouterData<refunds::RSync, RefundsData, RefundsResponseData>> {
    // Get UCS client
    let ucs_client = get_ucs_client(state)?;

    // Build auth metadata using standard UCS function
    let connector_auth_metadata = build_unified_connector_service_auth_metadata(
        merchant_connector_account,
        processor.get_account().get_id(),
        router_data.connector.clone(),
        None,
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to build UCS auth metadata for refund sync")?;

    // Transform router data to UCS refund sync request
    let ucs_refund_sync_request =
        payments_grpc::RefundServiceGetRequest::foreign_try_from(&router_data)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to transform router data to UCS refund sync request")?;

    // Build gRPC headers
    // Use merchant_id as profile_id fallback since RouterData doesn't have profile_id field
    let merchant_id = processor.get_account().get_id().clone();
    let profile_id = id_type::ProfileId::from_str(merchant_id.get_string_repr())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to convert merchant_id to profile_id for UCS refund")?;
    let lineage_ids = LineageIds::new(merchant_id, profile_id);
    let merchant_reference_id =
        id_type::PaymentReferenceId::from_str(router_data.payment_id.as_str())
            .inspect_err(|err| logger::warn!(error=?err, "Invalid PaymentId for UCS reference id"))
            .ok()
            .map(ucs_types::UcsReferenceId::Payment);
    let resource_id = router_data
        .refund_id
        .as_ref()
        .and_then(|refund_id| {
            id_type::RefundReferenceId::try_from(Cow::Owned(refund_id.to_string()))
                .inspect_err(
                    |err| logger::warn!(error=?err, "Invalid RefundId for UCS resource id"),
                )
                .ok()
        })
        .map(ucs_types::UcsResourceId::Refund);

    let grpc_header_builder = state
        .get_grpc_headers_ucs(rollout_settings.execution_mode)
        .payment_method(Some(router_data.payment_method))
        .payment_method_type(router_data.payment_method_type)
        .lineage_ids(lineage_ids)
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(merchant_reference_id)
        .resource_id(resource_id);

    let prev_refund_status = router_data.request.refund_status;

    // Make UCS refund sync call with logging wrapper
    Box::pin(ucs_logging_wrapper(
        router_data,
        state,
        ucs_refund_sync_request,
        grpc_header_builder,
        rollout_settings.clone(),
        |mut router_data, grpc_request, grpc_headers| async move {
            // Call UCS refund_sync method
            // UCS connector errors are handled by the wrapper — see `ucs_logging_wrapper`.
            let response = ucs_client
                .refund_get(grpc_request, connector_auth_metadata, grpc_headers)
                .await
                .attach_printable("UCS refund sync execution failed")?;

            let grpc_response = response.into_inner();

            // Transform UCS response back to RouterData
            let (refund_response_data, status_code) =
                handle_unified_connector_service_response_for_refund_get(
                    grpc_response.clone(),
                    prev_refund_status,
                )
                .attach_printable("Failed to transform UCS refund get response")?;

            router_data.response = refund_response_data;
            router_data.connector_http_status_code = Some(status_code);

            Ok((router_data, (), grpc_response))
        },
    ))
    .await
    .map(|(router_data, _flow_response)| router_data)
}

/// Execute a post-refund void using RefundService.VoidPostRefund.
#[instrument(skip_all)]
pub async fn call_unified_connector_service_for_refund_void_post_refund(
    state: &SessionState,
    processor: &Processor,
    router_data: RouterData<refunds::VoidPostRefund, RefundsData, RefundsResponseData>,
    rollout_settings: kill_switch::RolloutSettings,
    #[cfg(feature = "v1")] merchant_connector_account: MerchantConnectorAccountType,
    #[cfg(feature = "v2")] merchant_connector_account: MerchantConnectorAccountTypeDetails,
) -> RouterResult<RefundReverseUcsResponse> {
    let ucs_client = get_ucs_client(state)?;
    let connector_auth_metadata = build_unified_connector_service_auth_metadata(
        merchant_connector_account,
        processor.get_account().get_id(),
        router_data.connector.clone(),
        None,
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to build UCS auth metadata for refund reverse")?;
    let grpc_request =
        payments_grpc::RefundServiceVoidPostRefundRequest::foreign_try_from(&router_data)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to transform router data to UCS refund reverse request")?;

    let merchant_id = processor.get_account().get_id().clone();
    let profile_id = id_type::ProfileId::from_str(merchant_id.get_string_repr())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to convert merchant_id to profile_id for UCS refund reverse")?;
    let lineage_ids = LineageIds::new(merchant_id, profile_id);
    let merchant_reference_id =
        id_type::PaymentReferenceId::from_str(router_data.payment_id.as_str())
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to convert payment_id to UCS reference id")
            .map(ucs_types::UcsReferenceId::Payment)
            .map(Some)?;
    let resource_id = router_data
        .refund_id
        .as_ref()
        .map(|refund_id| {
            id_type::RefundReferenceId::try_from(Cow::Owned(refund_id.to_string()))
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to convert refund_id to UCS resource id")
        })
        .transpose()?
        .map(ucs_types::UcsResourceId::Refund);
    let grpc_header_builder = state
        .get_grpc_headers_ucs(rollout_settings.execution_mode)
        .payment_method(Some(router_data.payment_method))
        .payment_method_type(router_data.payment_method_type)
        .lineage_ids(lineage_ids)
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(merchant_reference_id)
        .resource_id(resource_id);

    Box::pin(ucs_logging_wrapper_granular(
        router_data,
        state,
        grpc_request,
        grpc_header_builder,
        rollout_settings.clone(),
        |mut router_data, grpc_request, grpc_headers| async move {
            let grpc_response = ucs_client
                .refund_void_post_refund(grpc_request, connector_auth_metadata, grpc_headers)
                .await
                .attach_printable("UCS refund reverse execution failed")?
                .into_inner();
            let (reverse_response, router_data_response, status_code) =
                handle_unified_connector_service_response_for_refund_void_post_refund(
                    grpc_response.clone(),
                )
                .attach_printable("Failed to transform UCS refund reverse response")?;

            router_data.connector_http_status_code = Some(status_code);
            router_data.response = router_data_response;

            Ok((router_data, reverse_response, grpc_response))
        },
    ))
    .await
    .map(|(_router_data, reverse_response)| reverse_response)
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("UCS refund reverse execution failed")
}

/// Execute a surcharge calculation call via UCS SurchargeService.Calculate.
///
/// This is a lightweight helper — it does not go through the full RouterData
/// machinery. It is called from `payments_submit_eligibility` after eligibility
/// checks pass.
#[cfg(all(feature = "oltp", feature = "v1"))]
#[instrument(skip_all, fields(connector_name))]
pub async fn call_unified_connector_service_for_surcharge_calculate(
    state: &SessionState,
    processor: &Processor,
    #[cfg(feature = "v1")] merchant_connector_account: MerchantConnectorAccountType,
    payments_surcharge_calculate_data: hyperswitch_domain_models::router_request_types::PaymentsSurchargeCalculationData,
    payment_id: &id_type::PaymentId,
    profile_id: &id_type::ProfileId,
    connector_name: String,
) -> RouterResult<
    Result<
        hyperswitch_domain_models::router_response_types::SurchargeCalculationResponseData,
        ErrorResponse,
    >,
> {
    let ucs_client = get_ucs_client(state)?;

    let connector_auth_metadata = build_unified_connector_service_auth_metadata(
        merchant_connector_account,
        processor.get_account().get_id(),
        connector_name.clone(),
        None,
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to build UCS auth metadata for surcharge calculate")?;

    // Build the gRPC request directly
    let amount = payments_grpc::Money {
        minor_amount: payments_surcharge_calculate_data.amount.get_amount_as_i64(),
        currency: payments_grpc::Currency::foreign_try_from(
            payments_surcharge_calculate_data.currency,
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to convert currency for surcharge gRPC request")?
        .into(),
    };
    let surcharge_request = payments_grpc::SurchargeServiceCalculateRequest {
        merchant_surcharge_id: Some(payment_id.get_string_repr().to_owned()),
        amount: Some(amount),
        card_bin: payments_surcharge_calculate_data.card_iin.clone(),
        postal_code: payments_surcharge_calculate_data.postal_code.clone(),
        previous_connector_surcharge_id: payments_surcharge_calculate_data
            .previous_connector_surcharge_id
            .clone(),
        country: payments_surcharge_calculate_data
            .country
            .as_ref()
            .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
            .map(|c| c.into()),
        surcharge_strategy: payments_surcharge_calculate_data
            .external_surcharge_strategy
            .as_ref()
            .map(|s| payments_grpc::SurchargeStrategy::foreign_from(*s).into()),
    };

    // Build gRPC headers
    let lineage_ids = LineageIds::new(processor.get_account().get_id().clone(), profile_id.clone());
    let merchant_reference_id = id_type::PaymentReferenceId::from_str(payment_id.get_string_repr())
        .inspect_err(
            |err| logger::warn!(error=?err, "Invalid PaymentId for surcharge UCS reference id"),
        )
        .ok()
        .map(ucs_types::UcsReferenceId::Payment);

    let grpc_header_builder = state
        .get_grpc_headers_ucs(ExecutionMode::Primary)
        .payment_method(None)
        .payment_method_type(None)
        .lineage_ids(lineage_ids)
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(merchant_reference_id)
        .resource_id(None);
    let grpc_headers = grpc_header_builder.build();

    let response = ucs_client
        .surcharge_calculate(surcharge_request, connector_auth_metadata, grpc_headers)
        .await;
    match response {
        Ok(response) => {
            let surcharge_response = Result::<
                hyperswitch_domain_models::router_response_types::SurchargeCalculationResponseData,
                ErrorResponse,
            >::foreign_try_from(response.into_inner())
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to parse UCS surcharge calculate response")?;

            Ok(surcharge_response)
        }
        Err(error) => {
            let error_response = match error.current_context() {
                UnifiedConnectorServiceError::ConnectorError(inner) => inner.as_ref().into(),
                error => {
                    let api_error: errors::ApiErrorResponse = error.switch();
                    let status_code = api_error.status_code().as_u16();
                    ErrorResponse {
                        status_code,
                        ..api_error.into()
                    }
                }
            };
            Ok(Err(error_response))
        }
    }
}

#[cfg(feature = "v1")]
fn extract_notify_connector_content_from_request(
    feature_data: FeatureTrackingData,
) -> CustomResult<payments_grpc::NotifyConnectorContent, errors::ApiErrorResponse> {
    match feature_data {
        FeatureTrackingData::SurchargeDetails(details) => {
            Ok(payments_grpc::NotifyConnectorContent {
                content: Some(
                    payments_grpc::notify_connector_content::Content::SurchargeContent(
                        payments_grpc::SurchargeContent {
                            connector_surcharge_id: details.external_surcharge_id.clone(),
                        },
                    ),
                ),
            })
        }
    }
}

#[cfg(all(feature = "oltp", feature = "v1"))]
#[instrument(skip_all, fields(connector_name))]
pub fn build_notify_connector_request(
    event: &Event,
    merchant_id: &id_type::MerchantId,
    merchant_connector_account: MerchantConnectorAccountType,
    connector_name: String,
    notify_feature_data: FeatureTrackingData,
) -> RouterResult<(
    payments_grpc::NotifyConnectorRequest,
    ConnectorAuthMetadata,
    payments_grpc::NotifyEventType,
)> {
    let connector_auth_metadata: ConnectorAuthMetadata =
        build_unified_connector_service_auth_metadata(
            merchant_connector_account,
            merchant_id,
            connector_name.clone(),
            None,
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to build UCS auth metadata for surcharge calculate")?;

    let notify_event_type = match event.event_type {
        api_models::enums::EventType::SurchargePaymentSucceeded => {
            payments_grpc::NotifyEventType::SurchargePaymentSucceeded
        }
        api_models::enums::EventType::SurchargeRefundSucceeded => {
            payments_grpc::NotifyEventType::SurchargeRefundSucceeded
        }
        _ => {
            return Err(errors::ApiErrorResponse::InternalServerError).attach_printable(format!(
                "Unsupported event type for connector notification: {:?}",
                event.event_type
            ))
        }
    };

    // Build NotifyConnectorRequest
    Ok((
        payments_grpc::NotifyConnectorRequest {
            event_id: event.event_id.clone(),
            event_type: notify_event_type.into(),
            content: Some(extract_notify_connector_content_from_request(
                notify_feature_data,
            )?),
            timestamp: event.created_at.assume_utc().unix_timestamp(),
            state: None,
            connector_feature_data: None,
        },
        connector_auth_metadata,
        notify_event_type,
    ))
}

/// Execute a notify connector call via UCS EventService.NotifyConnector.
///
/// This sends event notifications (e.g. surcharge payment succeeded) to the
/// unified connector service so that downstream connectors can act on them.
/// It does not go through the full RouterData machinery.
#[cfg(all(feature = "oltp", feature = "v1"))]
#[instrument(skip_all, fields(connector_name))]
pub async fn call_unified_connector_service_for_notify_connector(
    state: &SessionState,
    event: &Event,
    connector_auth_metadata: ConnectorAuthMetadata,
    notify_request: payments_grpc::NotifyConnectorRequest,
    notify_event_type: payments_grpc::NotifyEventType,
    merchant_id: &id_type::MerchantId,
    profile_id: &id_type::ProfileId,
) -> CustomResult<
    hyperswitch_domain_models::router_response_types::NotifyConnectorResponseData,
    errors::ApiClientError,
> {
    let lineage_ids = LineageIds::new(merchant_id.clone(), profile_id.clone());
    let merchant_reference_id = id_type::PaymentReferenceId::from_str(&event.primary_object_id)
        .inspect_err(
            |err| logger::warn!(error=?err, "Invalid primary_object_id for UCS reference id"),
        )
        .ok()
        .map(ucs_types::UcsReferenceId::Payment);

    let grpc_header_builder = state
        .get_grpc_headers_ucs(ExecutionMode::Primary)
        .payment_method(None)
        .payment_method_type(None)
        .lineage_ids(lineage_ids)
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(merchant_reference_id)
        .resource_id(None);

    let grpc_headers = grpc_header_builder.build();
    let ucs_client =
        get_ucs_client(state).change_context(errors::ApiClientError::ClientConstructionFailed)?;

    let response = ucs_client
        .notify_connector(
            notify_request,
            connector_auth_metadata,
            grpc_headers,
            notify_event_type,
        )
        .await
        .change_context(errors::ApiClientError::UnexpectedServerResponse)
        .attach_printable("UCS notify_connector gRPC call failed")?;

    let notify_connector_response_data =
        hyperswitch_domain_models::router_response_types::NotifyConnectorResponseData::foreign_try_from(
            response.into_inner(),
        )
        .change_context(errors::ApiClientError::ResponseDecodingFailed)
        .attach_printable("Failed to parse UCS notify_connector response")?;

    Ok(notify_connector_response_data)
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn call_unified_connector_service_for_surcharge_refund_init(
    state: &SessionState,
    processor: &Processor,
    account: MerchantConnectorAccountType,
    profile_id: &id_type::ProfileId,
    data: hyperswitch_domain_models::router_request_types::PaymentsSurchargeRefundInitData,
) -> RouterResult<payments_grpc::SurchargeServiceSurchargeRefundInitResponse> {
    let auth = build_unified_connector_service_auth_metadata(
        account,
        processor.get_account().get_id(),
        "interpayments".to_owned(),
        None,
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let headers = state
        .get_grpc_headers_ucs(ExecutionMode::Primary)
        .payment_method(None)
        .payment_method_type(None)
        .lineage_ids(LineageIds::new(
            processor.get_account().get_id().clone(),
            profile_id.clone(),
        ))
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(None)
        .resource_id(None)
        .build();
    let request =
        payments_grpc::SurchargeServiceSurchargeRefundInitRequest::foreign_try_from(&data)
            .change_context(errors::ApiErrorResponse::InternalServerError)?;
    get_ucs_client(state)?
        .surcharge_refund_init(request, auth, headers)
        .await
        .map(|response| response.into_inner())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("SurchargeRefundInit outcome is unknown; reconcile before retrying")
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn call_unified_connector_service_for_surcharge_refund_complete(
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    account: MerchantConnectorAccountType,
    profile_id: &id_type::ProfileId,
    data: hyperswitch_domain_models::router_request_types::PaymentsSurchargeRefundCompleteData,
) -> RouterResult<payments_grpc::SurchargeServiceSurchargeRefundCompleteResponse> {
    let auth = build_unified_connector_service_auth_metadata(
        account,
        merchant_id,
        "interpayments".to_owned(),
        None,
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let headers = state
        .get_grpc_headers_ucs(ExecutionMode::Primary)
        .payment_method(None)
        .payment_method_type(None)
        .lineage_ids(LineageIds::new(merchant_id.clone(), profile_id.clone()))
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(None)
        .resource_id(None)
        .build();
    let request =
        payments_grpc::SurchargeServiceSurchargeRefundCompleteRequest::foreign_from(&data);
    get_ucs_client(state)?
        .surcharge_refund_complete(request, auth, headers)
        .await
        .map(|response| response.into_inner())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("SurchargeRefundComplete outcome is unknown; reconcile before retrying")
}

#[cfg(test)]
mod routing_fallback_tests {
    use super::*;

    #[test]
    fn unsampled_rollout_uses_direct_for_both_previous_gateways() {
        for execution_mode in [ExecutionMode::Primary, ExecutionMode::Shadow] {
            let rollout = RolloutExecutionResult {
                should_execute: false,
                execution_mode,
                ..Default::default()
            };
            for previous_gateway in [
                None,
                Some(GatewaySystem::Direct),
                Some(GatewaySystem::UnifiedConnectorService),
            ] {
                let (gateway, path) = decide_execution_path(
                    ConnectorIntegrationType::DirectandUCSConnector,
                    previous_gateway,
                    rollout_execution_mode(&rollout),
                )
                .expect("direct routing is supported");
                assert!(matches!(gateway, GatewaySystem::Direct));
                assert!(matches!(path, ExecutionPath::Direct));
            }
        }
    }

    #[test]
    fn explicitly_sampled_shadow_is_preserved_unless_disabled() {
        let rollout = RolloutExecutionResult {
            should_execute: true,
            execution_mode: ExecutionMode::Shadow,
            ..Default::default()
        };
        for (availability, expect_shadow) in [
            (UcsAvailability::Enabled, true),
            (UcsAvailability::ShadowDisabled, false),
        ] {
            let (_, path) = decide_execution_path(
                ConnectorIntegrationType::DirectandUCSConnector,
                None,
                resolve_execution_mode(rollout_execution_mode(&rollout), availability),
            )
            .expect("shadow routing is supported");
            assert_eq!(
                matches!(path, ExecutionPath::ShadowUnifiedConnectorService),
                expect_shadow
            );
        }
    }

    #[test]
    fn ucs_only_connectors_remain_exempt_from_kill_switch_fallback() {
        assert!(!is_kill_switch_applicable(
            ConnectorIntegrationType::UcsConnector,
            &CallConnectorAction::Trigger,
        ));
        assert!(is_kill_switch_applicable(
            ConnectorIntegrationType::DirectandUCSConnector,
            &CallConnectorAction::Trigger,
        ));
    }
}
