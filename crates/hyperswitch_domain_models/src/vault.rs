use api_models::payment_methods;
#[cfg(feature = "v2")]
use common_utils::{crypto::Encryptable, errors::CustomResult, ext_traits::OptionExt};
#[cfg(feature = "v2")]
use error_stack::ResultExt;
#[cfg(feature = "v2")]
use hyperswitch_masking::PeekInterface;
#[cfg(feature = "v2")]
use router_env::logger;
use serde::{Deserialize, Serialize};

use crate::{errors, payment_method_data};

#[derive(Debug, Deserialize, Serialize, Clone)]
pub enum PaymentMethodVaultingData {
    Card(payment_methods::CardDetail),
    NetworkToken(payment_method_data::NetworkTokenDetails),
    CardNumber(cards::CardNumber),
    BankDebit(payment_method_data::BankDebitDetail),
    Wallet(payment_method_data::WalletDetail),
    BankRedirect(payment_method_data::BankRedirectDetail),
}
#[derive(Debug, Deserialize, Serialize, Clone)]
pub enum FingerprintData {
    Card(FingerprintCardData),
    NetworkToken(FingerprintNetworkTokenData),
    CardNumber(cards::CardNumber),
    BankDebit(FingerprintBankDebitData),
    Wallet(FingerprintWalletData),
    BankRedirect(FingerprintBankRedirectData),
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintBankRedirectData {
    OpenBanking {
        account_number: Option<hyperswitch_masking::Secret<String>>,
        sort_code: Option<hyperswitch_masking::Secret<String>>,
        iban: Option<hyperswitch_masking::Secret<String>>,
    },
    Trustly {
        connector_instrument_id: hyperswitch_masking::Secret<String>,
    },
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintWalletData {
    ApplePayDecryptedData {
        application_primary_account_number: cards::CardNumber,
        expiry_month: hyperswitch_masking::Secret<String>,
        expiry_year: hyperswitch_masking::Secret<String>,
    },
}
#[derive(Debug, Deserialize, Serialize, Clone)]
pub enum AuxiliaryFingerprintData {
    CardNumber(cards::CardNumber),
    NetworkToken(cards::NetworkToken),
    CardNumberData(cards::CardNumber),
    BankDebit(hyperswitch_masking::Secret<String>),
    BankRedirect(hyperswitch_masking::Secret<String>),
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintBankDebitData {
    Ach {
        account_number: hyperswitch_masking::Secret<String>,
        routing_number: hyperswitch_masking::Secret<String>,
    },
}

#[derive(Debug, Default, Deserialize, Serialize, Clone)]
pub struct FingerprintCardData {
    card_number: cards::CardNumber,
    card_exp_month: hyperswitch_masking::Secret<String>,
    card_exp_year: hyperswitch_masking::Secret<String>,
}

#[derive(Debug, Default, Deserialize, Serialize, Clone)]
pub struct FingerprintNetworkTokenData {
    network_token: cards::NetworkToken,
    network_token_exp_month: hyperswitch_masking::Secret<String>,
    network_token_exp_year: hyperswitch_masking::Secret<String>,
}

impl PaymentMethodVaultingData {
    #[cfg(feature = "v2")]
    pub fn get_card(&self) -> Option<&payment_methods::CardDetail> {
        match self {
            Self::Card(card) => Some(card),
            Self::NetworkToken(_)
            | Self::CardNumber(_)
            | Self::BankDebit(_)
            | Self::Wallet(_)
            | Self::BankRedirect(_) => None,
        }
    }

    #[cfg(feature = "v2")]
    pub fn set_card_cvc(&mut self, card_cvc: hyperswitch_masking::Secret<String>) {
        match self {
            Self::Card(card_details) => {
                card_details.card_cvc = Some(card_cvc);
            }
            Self::NetworkToken(_)
            | Self::CardNumber(_)
            | Self::BankDebit(_)
            | Self::Wallet(_)
            | Self::BankRedirect(_) => {}
        }
    }

    #[cfg(feature = "v2")]
    pub fn convert_to_raw_payment_method_data(
        &self,
    ) -> Option<payment_methods::RawPaymentMethodData> {
        match self {
            Self::Card(card) => Some(payment_methods::RawPaymentMethodData::Card(card.clone())),
            // Raw payment methods data is not available for network tokens
            Self::NetworkToken(_) => None,
            // When it is card number populated_payment_methods_data_and_get_payment_method_vaulting_data
            // will be called which will populated the payment methods data for card number and convert it to type CardDetail
            Self::CardNumber(_) => None,
            Self::BankDebit(bank_debit) => Some(payment_methods::RawPaymentMethodData::BankDebit(
                bank_debit.clone().into(),
            )),
            Self::Wallet(wallet) => Some(payment_methods::RawPaymentMethodData::Wallet(
                payment_methods::RawWalletDetail::from(payment_methods::WalletDetail::from(
                    wallet.clone(),
                )),
            )),
            Self::BankRedirect(_) => None,
        }
    }

    #[cfg(feature = "v2")]
    pub fn populated_payment_methods_data_and_get_payment_method_vaulting_data(
        &self,
        payment_methods_data_optional: Option<
            &Encryptable<payment_method_data::PaymentMethodsData>,
        >,
    ) -> CustomResult<Self, errors::api_error_response::ApiErrorResponse> {
        match self {
            Self::Card(card_details) => {
                let payment_methods_data = payment_methods_data_optional
                    .get_required_value("payment methods data")
                    .change_context(
                            errors::api_error_response::ApiErrorResponse::InternalServerError,
                        )
                    .attach_printable("failed to get payment methods data for payment method vaulting data type card number")?;

                let payment_methods_data = payment_methods_data_optional
                    .get_required_value("payment methods data")
                    .change_context(
                            errors::api_error_response::ApiErrorResponse::InternalServerError,
                        )
                    .attach_printable("failed to get payment methods data for payment method vaulting data type card number")?;

                let card_detail = Self::populated_payment_methods_data_for_payment_method_vaulting_data_card_number(
                        &card_details.card_number,
                        card_details.card_cvc.clone(),
                        payment_methods_data,
                    )?;

                Ok(Self::Card(card_detail))
            }
            Self::NetworkToken(_)
            | Self::BankDebit(_)
            | Self::Wallet(_)
            | Self::BankRedirect(_) => Ok(self.clone()),
            Self::CardNumber(card_number) => {
                let payment_methods_data = payment_methods_data_optional
                    .get_required_value("payment methods data")
                    .change_context(
                            errors::api_error_response::ApiErrorResponse::InternalServerError,
                        )
                    .attach_printable("failed to get payment methods data for payment method vaulting data type card number")?;

                let card_detail = Self::populated_payment_methods_data_for_payment_method_vaulting_data_card_number(
                        card_number,
                        None,
                        payment_methods_data,
                    )?;

                Ok(Self::Card(card_detail))
            }
        }
    }

    #[cfg(feature = "v2")]
    pub fn populated_payment_methods_data_for_payment_method_vaulting_data_card_number(
        card_number: &cards::CardNumber,
        card_cvc: Option<hyperswitch_masking::Secret<String>>,
        payment_methods_data: &Encryptable<payment_method_data::PaymentMethodsData>,
    ) -> CustomResult<payment_methods::CardDetail, errors::api_error_response::ApiErrorResponse>
    {
        let stored_card_metadata = payment_methods_data
            .clone()
            .into_inner()
            .get_card_details()
            .get_required_value("card payment methods data")
            .change_context(errors::api_error_response::ApiErrorResponse::InternalServerError)
            .attach_printable("failed to get stored card payment methods details")?;

        let card_with_details = payment_method_data::CardNumberWithStoredDetails::new(
            card_number.clone(),
            card_cvc.clone(),
            stored_card_metadata,
        );

        payment_methods::CardDetail::try_from(card_with_details)
            .change_context(errors::api_error_response::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "Failed to create card details for payment method vaulting data type card number ",
            )
    }

    #[cfg(feature = "v2")]
    pub fn get_payment_methods_data(&self) -> payment_method_data::PaymentMethodsData {
        match self {
            Self::Card(card) => payment_method_data::PaymentMethodsData::Card(
                payment_method_data::CardDetailsPaymentMethod::from(card.clone()),
            ),
            Self::NetworkToken(network_token) => {
                payment_method_data::PaymentMethodsData::NetworkToken(
                    payment_method_data::NetworkTokenDetailsPaymentMethod::from(
                        network_token.clone(),
                    ),
                )
            }
            Self::CardNumber(_card_number) => payment_method_data::PaymentMethodsData::Card(
                payment_method_data::CardDetailsPaymentMethod {
                    last4_digits: None,
                    issuer_country: None,
                    #[cfg(feature = "v1")]
                    issuer_country_code: None,
                    expiry_month: None,
                    expiry_year: None,
                    nick_name: None,
                    card_holder_name: None,
                    card_isin: None,
                    card_issuer: None,
                    card_network: None,
                    card_type: None,
                    card_subtype: None,
                    card_segment_type: None,
                    funding_source: None,
                    saved_to_locker: false,
                    #[cfg(feature = "v1")]
                    co_badged_card_data: None,
                },
            ),
            Self::BankDebit(bank_debit) => payment_method_data::PaymentMethodsData::BankDebit(
                payment_method_data::BankDebitDetailsPaymentMethod::from(bank_debit.clone()),
            ),
            Self::Wallet(wallet) => {
                let (is_device_pan, google_pay_auth_method) = match wallet {
                    payment_method_data::WalletDetail::ApplePayDecryptedData { .. } => (true, None),
                    payment_method_data::WalletDetail::GooglePayDecryptedData {
                        auth_method,
                        ..
                    } => match auth_method {
                        Some(common_enums::GooglePayAuthMethod::Cryptogram) => (true, *auth_method),
                        Some(common_enums::GooglePayAuthMethod::PanOnly) | None => {
                            (false, *auth_method)
                        }
                    },
                };
                let wallet_info = match wallet {
                    payment_method_data::WalletDetail::ApplePayDecryptedData {
                        application_primary_account_number,
                        expiry_month,
                        expiry_year,
                        device_manufacturer_identifier: _,
                    }
                    | payment_method_data::WalletDetail::GooglePayDecryptedData {
                        application_primary_account_number,
                        expiry_month,
                        expiry_year,
                        auth_method: _,
                    } => payment_methods::PaymentMethodDataWalletInfo {
                        last4: Some(application_primary_account_number.get_last4()),
                        device_pan_bin: is_device_pan
                            .then(|| application_primary_account_number.get_card_isin()),
                        device_pan_extended_bin: None,
                        device_pan_last4: is_device_pan
                            .then(|| application_primary_account_number.get_last4()),
                        device_pan_exp_month: is_device_pan.then(|| expiry_month.clone()),
                        device_pan_exp_year: is_device_pan.then(|| expiry_year.clone()),
                        auth_method: google_pay_auth_method,
                        card_bin: matches!(
                            google_pay_auth_method,
                            Some(common_enums::GooglePayAuthMethod::PanOnly)
                        )
                        .then(|| application_primary_account_number.get_card_isin()),
                        card_network: None,
                        card_type: None,
                        card_exp_month: Some(expiry_month.clone()),
                        card_exp_year: Some(expiry_year.clone()),
                        auth_code: None,
                        provider_details: None,
                        email: None,
                    },
                };
                payment_method_data::PaymentMethodsData::WalletDetails(wallet_info)
            }
            Self::BankRedirect(bank_redirect) => match bank_redirect.clone() {
                payment_method_data::BankRedirectDetail::OpenBanking {
                    iban,
                    account_number,
                    sort_code,
                } => payment_method_data::PaymentMethodsData::BankRedirect(
                    payment_method_data::BankRedirectDetailsPaymentMethod::OpenBanking {
                        masked_iban: iban.map(|iban| {
                            common_utils::new_type::mask_sensitive_field(iban.peek(), 4)
                        }),
                        masked_account_number: account_number.map(|account_number| {
                            common_utils::new_type::mask_sensitive_field(account_number.peek(), 4)
                        }),
                        masked_sort_code: sort_code.map(|sort_code| {
                            common_utils::new_type::mask_sensitive_field(sort_code.peek(), 4)
                        }),
                        account_holder_name: None,
                        bank_name: None,
                    },
                ),
                payment_method_data::BankRedirectDetail::Trustly { .. } => {
                    payment_method_data::PaymentMethodsData::BankRedirect(
                        payment_method_data::BankRedirectDetailsPaymentMethod::Trustly {
                            bank_last_digits: None,
                            account_holder_name: None,
                            bank_name: None,
                        },
                    )
                }
            },
        }
    }

    pub fn to_fingerprint_data(&self) -> FingerprintData {
        match self {
            Self::Card(card) => FingerprintData::Card(FingerprintCardData {
                card_number: card.card_number.clone(),
                card_exp_month: card.card_exp_month.clone(),
                card_exp_year: card.card_exp_year.clone(),
            }),
            Self::NetworkToken(nt) => FingerprintData::NetworkToken(FingerprintNetworkTokenData {
                network_token: nt.network_token.clone(),
                network_token_exp_month: nt.network_token_exp_month.clone(),
                network_token_exp_year: nt.network_token_exp_year.clone(),
            }),
            Self::CardNumber(card_number) => FingerprintData::CardNumber(card_number.clone()),
            Self::BankDebit(bank_debit) => {
                FingerprintData::BankDebit(Self::get_bank_debit_fingerprint_data(bank_debit))
            }
            Self::Wallet(wallet) => {
                let (application_primary_account_number, expiry_month, expiry_year) = match wallet {
                    payment_method_data::WalletDetail::ApplePayDecryptedData {
                        application_primary_account_number,
                        expiry_month,
                        expiry_year,
                        device_manufacturer_identifier: _,
                    }
                    | payment_method_data::WalletDetail::GooglePayDecryptedData {
                        application_primary_account_number,
                        expiry_month,
                        expiry_year,
                        auth_method: _,
                    } => (
                        application_primary_account_number.clone(),
                        expiry_month.clone(),
                        expiry_year.clone(),
                    ),
                };
                FingerprintData::Wallet(FingerprintWalletData::ApplePayDecryptedData {
                    application_primary_account_number,
                    expiry_month,
                    expiry_year,
                })
            }
            Self::BankRedirect(bank_redirect) => match bank_redirect {
                payment_method_data::BankRedirectDetail::OpenBanking {
                    iban,
                    account_number,
                    sort_code,
                } => FingerprintData::BankRedirect(FingerprintBankRedirectData::OpenBanking {
                    iban: iban.clone(),
                    account_number: account_number.clone(),
                    sort_code: sort_code.clone(),
                }),
                payment_method_data::BankRedirectDetail::Trustly {
                    connector_instrument_id,
                } => FingerprintData::BankRedirect(FingerprintBankRedirectData::Trustly {
                    connector_instrument_id: connector_instrument_id.clone(),
                }),
            },
        }
    }

    pub fn to_auxiliary_fingerprint_data(&self) -> Option<AuxiliaryFingerprintData> {
        Some(match self {
            Self::Card(card) => AuxiliaryFingerprintData::CardNumber(card.card_number.clone()),
            Self::NetworkToken(nt) => {
                AuxiliaryFingerprintData::NetworkToken(nt.network_token.clone())
            }
            Self::CardNumber(card_number) => {
                AuxiliaryFingerprintData::CardNumber(card_number.clone())
            }
            Self::BankDebit(bank_debit) => {
                let account_number = match bank_debit {
                    payment_method_data::BankDebitDetail::Ach { account_number, .. } => {
                        account_number.clone()
                    }
                };
                AuxiliaryFingerprintData::BankDebit(account_number)
            }
            Self::Wallet(
                payment_method_data::WalletDetail::ApplePayDecryptedData {
                    application_primary_account_number,
                    ..
                }
                | payment_method_data::WalletDetail::GooglePayDecryptedData {
                    application_primary_account_number,
                    expiry_month: _,
                    expiry_year: _,
                    auth_method: _,
                },
            ) => AuxiliaryFingerprintData::CardNumber(application_primary_account_number.clone()),
            Self::BankRedirect(bank_redirect) => match bank_redirect {
                payment_method_data::BankRedirectDetail::OpenBanking {
                    iban,
                    account_number,
                    ..
                } => AuxiliaryFingerprintData::BankRedirect(
                    account_number.clone().or_else(|| iban.clone())?,
                ),
                payment_method_data::BankRedirectDetail::Trustly {
                    connector_instrument_id,
                } => AuxiliaryFingerprintData::BankRedirect(connector_instrument_id.clone()),
            },
        })
    }

    pub fn get_bank_debit_fingerprint_data(
        bank_debit: &payment_method_data::BankDebitDetail,
    ) -> FingerprintBankDebitData {
        let (account_number, routing_number) = match bank_debit {
            payment_method_data::BankDebitDetail::Ach {
                account_number,
                routing_number,
                ..
            } => (account_number.clone(), routing_number.clone()),
        };
        FingerprintBankDebitData::Ach {
            account_number,
            routing_number,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub enum PaymentMethodCustomVaultingData {
    CardData(CardCustomData),
    NetworkTokenData(NetworkTokenCustomData),
}

impl Default for PaymentMethodCustomVaultingData {
    fn default() -> Self {
        Self::CardData(CardCustomData::default())
    }
}

#[derive(Debug, Default, Deserialize, Serialize, Clone)]
pub struct CardCustomData {
    pub card_number: Option<cards::CardNumber>,
    pub card_exp_month: Option<hyperswitch_masking::Secret<String>>,
    pub card_exp_year: Option<hyperswitch_masking::Secret<String>>,
    pub card_cvc: Option<hyperswitch_masking::Secret<String>>,
}

#[derive(Debug, Default, Deserialize, Serialize, Clone)]
pub struct NetworkTokenCustomData {
    pub network_token: Option<cards::NetworkToken>,
    pub network_token_exp_month: Option<hyperswitch_masking::Secret<String>>,
    pub network_token_exp_year: Option<hyperswitch_masking::Secret<String>>,
    pub cryptogram: Option<hyperswitch_masking::Secret<String>>,
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V1VaultEntityId {
    merchant_id: common_utils::id_type::MerchantId,
    customer_id: common_utils::id_type::CustomerId,
}

#[cfg(feature = "v1")]
impl V1VaultEntityId {
    pub fn new(
        merchant_id: common_utils::id_type::MerchantId,
        customer_id: common_utils::id_type::CustomerId,
    ) -> Self {
        Self {
            merchant_id,
            customer_id,
        }
    }

    pub fn get_string_repr(&self) -> String {
        format!(
            "{}_{}",
            self.merchant_id.get_string_repr(),
            self.customer_id.get_string_repr()
        )
    }
}

#[cfg(feature = "v1")]
impl Serialize for V1VaultEntityId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.get_string_repr())
    }
}

#[cfg(feature = "v1")]
impl<'de> Deserialize<'de> for V1VaultEntityId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        let parts: Vec<&str> = s.splitn(2, '_').collect();

        let merchant_part = parts.first().ok_or_else(|| {
            serde::de::Error::custom(
                "Invalid V1VaultEntityId format: expected 'merchant_id_customer_id'",
            )
        })?;

        let customer_part = parts.get(1).ok_or_else(|| {
            serde::de::Error::custom(
                "Invalid V1VaultEntityId format: expected 'merchant_id_customer_id'",
            )
        })?;

        Ok(Self {
            merchant_id: common_utils::id_type::MerchantId::wrap((*merchant_part).to_string())
                .map_err(serde::de::Error::custom)?,
            customer_id: common_utils::id_type::CustomerId::wrap((*customer_part).to_string())
                .map_err(serde::de::Error::custom)?,
        })
    }
}

#[cfg(feature = "v2")]
impl TryFrom<payment_methods::PaymentMethodCreateData> for PaymentMethodVaultingData {
    type Error = error_stack::Report<errors::api_error_response::ApiErrorResponse>;
    fn try_from(item: payment_methods::PaymentMethodCreateData) -> Result<Self, Self::Error> {
        match item {
            payment_methods::PaymentMethodCreateData::Card(card) => {
                Ok(Self::Card(payment_methods::CardDetail {
                    card_cvc: None, // card cvc should not be used for vaulting
                    ..card
                }))
            }
            payment_methods::PaymentMethodCreateData::BankDebit(bank_debit) => {
                Ok(Self::BankDebit(bank_debit.into()))
            }
            payment_methods::PaymentMethodCreateData::ProxyCard(card) => Err(
                errors::api_error_response::ApiErrorResponse::UnprocessableEntity {
                    message: "Proxy Card for PaymentMethodCreateData".to_string(),
                }
                .into(),
            ),
            payment_methods::PaymentMethodCreateData::Wallet(wallet) => match wallet {
                payment_methods::WalletPaymentMethodData::ApplePayDecrypted(
                    apple_pay_decrypted,
                ) => Ok(Self::Wallet(From::from(apple_pay_decrypted.decrypted_data))),
                payment_methods::WalletPaymentMethodData::GooglePayDecrypted(
                    google_pay_decrypted,
                ) => Ok(Self::Wallet(From::from(
                    google_pay_decrypted.decrypted_data,
                ))),
                _ => Err(
                    errors::api_error_response::ApiErrorResponse::UnprocessableEntity {
                        message: "Wallet for PaymentMethodCreateData".to_string(),
                    }
                    .into(),
                ),
            },
            payment_methods::PaymentMethodCreateData::BankRedirect(_) => Err(
                errors::api_error_response::ApiErrorResponse::UnprocessableEntity {
                    message: "BankRedirect for PaymentMethodCreateData".to_string(),
                }
                .into(),
            ),
        }
    }
}

#[cfg(feature = "v1")]
impl From<payment_methods::PaymentMethodCreateData> for PaymentMethodVaultingData {
    fn from(item: payment_methods::PaymentMethodCreateData) -> Self {
        match item {
            payment_methods::PaymentMethodCreateData::Card(card) => {
                Self::Card(payment_methods::CardDetail {
                    card_cvc: None, // card cvc should not be used for vaulting
                    ..card
                })
            }
            payment_methods::PaymentMethodCreateData::BankDebit(bank_debit_detail) => {
                Self::BankDebit(bank_debit_detail.into())
            }
            payment_methods::PaymentMethodCreateData::Wallet(wallet_detail) => {
                Self::Wallet(wallet_detail.into())
            }
            payment_methods::PaymentMethodCreateData::BankRedirect(bank_redirect_detail) => {
                Self::BankRedirect(bank_redirect_detail.into())
            }
        }
    }
}

impl TryFrom<PaymentMethodVaultingData> for PaymentMethodCustomVaultingData {
    type Error = error_stack::Report<errors::api_error_response::ApiErrorResponse>;

    fn try_from(item: PaymentMethodVaultingData) -> Result<Self, Self::Error> {
        match item {
            PaymentMethodVaultingData::Card(card_data) => Ok(Self::CardData(CardCustomData {
                card_number: Some(card_data.card_number),
                card_exp_month: Some(card_data.card_exp_month),
                card_exp_year: Some(card_data.card_exp_year),
                card_cvc: card_data.card_cvc,
            })),
            PaymentMethodVaultingData::NetworkToken(network_token_data) => {
                Ok(Self::NetworkTokenData(NetworkTokenCustomData {
                    network_token: Some(network_token_data.network_token),
                    network_token_exp_month: Some(network_token_data.network_token_exp_month),
                    network_token_exp_year: Some(network_token_data.network_token_exp_year),
                    cryptogram: network_token_data.cryptogram,
                }))
            }
            PaymentMethodVaultingData::CardNumber(card_number_data) => {
                Ok(Self::CardData(CardCustomData {
                    card_number: Some(card_number_data),
                    card_exp_month: None,
                    card_exp_year: None,
                    card_cvc: None,
                }))
            }
            PaymentMethodVaultingData::BankDebit(_) => Err(
                errors::api_error_response::ApiErrorResponse::NotImplemented {
                    message: errors::api_error_response::NotImplementedMessage::Reason(
                        "PaymentMethodCustomVaultingData not implemented for BankDebit".to_string(),
                    ),
                },
            )?,
            PaymentMethodVaultingData::Wallet(_) => Err(
                errors::api_error_response::ApiErrorResponse::NotImplemented {
                    message: errors::api_error_response::NotImplementedMessage::Reason(
                        "PaymentMethodCustomVaultingData not implemented for Wallet".to_string(),
                    ),
                },
            )?,
            PaymentMethodVaultingData::BankRedirect(_) => Err(
                errors::api_error_response::ApiErrorResponse::NotImplemented {
                    message: errors::api_error_response::NotImplementedMessage::Reason(
                        "PaymentMethodCustomVaultingData not implemented for BankRedirect"
                            .to_string(),
                    ),
                },
            )?,
        }
    }
}

#[cfg(feature = "v2")]
impl From<payment_methods::Card> for PaymentMethodVaultingData {
    fn from(card: payment_methods::Card) -> Self {
        let card_network = card.card_brand.and_then(|brand| {
            brand
                .parse()
                .inspect_err(|e| {
                    logger::warn!(
                        "Failed to parse card brand '{}' to CardNetwork: {:?}",
                        brand,
                        e
                    );
                })
                .ok()
        });

        Self::Card(payment_methods::CardDetail {
            card_number: card.card_number,
            card_exp_month: card.card_exp_month,
            card_exp_year: card.card_exp_year,
            card_holder_name: card.name_on_card,
            card_cvc: None,
            card_network,
            nick_name: card.nick_name.map(hyperswitch_masking::Secret::new),
            card_issuing_country: None,
            card_issuer: None,
            card_type: None,
            card_subtype: None,
            card_segment_type: None,
            funding_source: None,
        })
    }
}

#[cfg(feature = "v2")]
impl From<payment_methods::Card> for payment_method_data::NetworkTokenDetails {
    fn from(card: payment_methods::Card) -> Self {
        let card_network = card.card_brand.and_then(|brand| {
            brand
                .parse()
                .inspect_err(|e| {
                    logger::warn!(
                        "Failed to parse card brand '{}' to CardNetwork: {:?}",
                        brand,
                        e
                    );
                })
                .ok()
        });

        Self {
            network_token: card.card_number.into(),
            network_token_exp_month: card.card_exp_month,
            network_token_exp_year: card.card_exp_year,
            cryptogram: None,
            card_issuer: None,
            card_network,
            card_type: None,
            card_issuing_country: None,
            card_holder_name: card.name_on_card,
            nick_name: card.nick_name.map(hyperswitch_masking::Secret::new),
            par: None,
        }
    }
}
