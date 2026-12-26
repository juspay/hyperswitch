#[cfg(feature = "v2")]
pub use api_models::payment_methods::{
    BankDebitDetailUpdate, CardDetail, CardDetailFromLocker, CardDetailsPaymentMethod,
    CardNetworkTokenizeRequest, CardNetworkTokenizeResponse, CardType,
    CustomerPaymentMethodResponseItem, DefaultPaymentMethod, DeleteTokenizeByTokenRequest,
    GetNetworkTokenEiligibilityResponse, GetTokenizePayloadRequest, GetTokenizePayloadResponse,
    ListCountriesCurrenciesRequest, MigrateCardDetail, NetworkTokenDetailsPaymentMethod,
    NetworkTokenDetailsResponse, NetworkTokenEligibilityRequest, NetworkTokenResponse,
    PaymentMethodCollectLinkRenderRequest, PaymentMethodCollectLinkRequest, PaymentMethodCreate,
    PaymentMethodCreateData, PaymentMethodDeleteResponse, PaymentMethodDetailsResponse,
    PaymentMethodId, PaymentMethodIntentConfirm, PaymentMethodIntentCreate, PaymentMethodListData,
    PaymentMethodListResponseForSession, PaymentMethodMigrate, PaymentMethodMigrateResponse,
    PaymentMethodResponse, PaymentMethodResponseData, PaymentMethodUpdate, PaymentMethodUpdateData,
    PaymentMethodsData, ProxyCardDetails, RequestPaymentMethodTypes, TokenDataResponse,
    TokenDetailsResponse, TokenizePayloadEncrypted, TokenizePayloadRequest, TokenizedCardValue1,
    TokenizedCardValue2, TokenizedWalletValue1, TokenizedWalletValue2,
    TotalPaymentMethodCountResponse, WalletPaymentMethodData,
};
#[cfg(feature = "v1")]
pub use api_models::payment_methods::{
    CardDetail, CardDetailFromLocker, CardDetailsPaymentMethod, CardNetworkTokenizeRequest,
    CardNetworkTokenizeResponse, ConnectorMandateRevokeRequest, ConnectorMandateRevokeResponse,
    ConnectorMandateRevokeResult, CustomerPaymentMethod, CustomerPaymentMethodUpdateResponse,
    CustomerPaymentMethodsListResponse, DefaultPaymentMethod, DeleteTokenizeByTokenRequest,
    GetTokenizePayloadRequest, GetTokenizePayloadResponse, ListCountriesCurrenciesRequest,
    MigrateCardDetail, PaymentMethodCollectLinkRenderRequest, PaymentMethodCollectLinkRequest,
    PaymentMethodCreate, PaymentMethodCreateData, PaymentMethodDeleteResponse, PaymentMethodId,
    PaymentMethodListRequest, PaymentMethodListResponse, PaymentMethodMigrate,
    PaymentMethodMigrateResponse, PaymentMethodResponse, PaymentMethodUpdate, PaymentMethodsData,
    TokenizeCardRequest, TokenizeDataRequest, TokenizePayloadEncrypted, TokenizePayloadRequest,
    TokenizePaymentMethodRequest, TokenizedCardValue1, TokenizedCardValue2, TokenizedWalletValue1,
    TokenizedWalletValue2,
};
use error_stack::report;

use crate::core::{
    errors::{self, RouterResult},
    payments::helpers::validate_payment_method_type_against_payment_method,
};
#[cfg(feature = "v2")]
use crate::utils;

pub(crate) trait PaymentMethodCreateExt {
    fn validate(&self) -> RouterResult<()>;
}

// convert self.payment_method_type to payment_method and compare it against self.payment_method
#[cfg(feature = "v1")]
impl PaymentMethodCreateExt for PaymentMethodCreate {
    fn validate(&self) -> RouterResult<()> {
        if let Some(pm) = self.payment_method {
            if let Some(payment_method_type) = self.payment_method_type {
                if !validate_payment_method_type_against_payment_method(pm, payment_method_type) {
                    return Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                        message: "Invalid 'payment_method_type' provided".to_string()
                    })
                    .attach_printable("Invalid payment method type"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "v2")]
impl PaymentMethodCreateExt for PaymentMethodCreate {
    fn validate(&self) -> RouterResult<()> {
        utils::when(
            self.payment_method_type != api_models::enums::PaymentMethod::Card
                && self.payment_method_subtype.is_none(),
            || {
                Err(report!(errors::ApiErrorResponse::MissingRequiredField {
                    field_name: "payment_method_subtype".into()
                }))
            },
        )?;

        utils::when(
            self.payment_method_subtype
                .is_some_and(|payment_method_subtype| {
                    !validate_payment_method_type_against_payment_method(
                        self.payment_method_type,
                        payment_method_subtype,
                    )
                }),
            || {
                Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid 'payment_method_type' provided".to_string()
                })
                .attach_printable("Invalid payment method type"))
            },
        )?;

        utils::when(
            !Self::validate_payment_method_data_against_payment_method(
                self.payment_method_type,
                self.payment_method_data.clone(),
            ),
            || {
                Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid 'payment_method_data' provided".to_string()
                })
                .attach_printable("Invalid payment method data"))
            },
        )?;
        Ok(())
    }
}

#[cfg(feature = "v2")]
impl PaymentMethodCreateExt for PaymentMethodIntentConfirm {
    fn validate(&self) -> RouterResult<()> {
        utils::when(
            !validate_payment_method_type_against_payment_method(
                self.payment_method_type,
                self.payment_method_subtype,
            ),
            || {
                Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid 'payment_method_type' provided".to_string()
                })
                .attach_printable("Invalid payment method type"))
            },
        )?;

        utils::when(
            !Self::validate_payment_method_data_against_payment_method(
                self.payment_method_type,
                self.payment_method_data.clone(),
            ),
            || {
                Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid 'payment_method_data' provided".to_string()
                })
                .attach_printable("Invalid payment method data"))
            },
        )?;
        Ok(())
    }
}

#[cfg(feature = "v2")]
pub(crate) trait PaymentMethodSessionExt {
    fn validate(
        &self,
        payment_method_session: &hyperswitch_domain_models::payment_methods::PaymentMethodSession,
    ) -> RouterResult<()>;
}

#[cfg(feature = "v2")]
impl PaymentMethodSessionExt for api_models::payment_methods::PaymentMethodSessionConfirmRequest {
    fn validate(
        &self,
        payment_method_session: &hyperswitch_domain_models::payment_methods::PaymentMethodSession,
    ) -> RouterResult<()> {
        let data = &self.payment_method_data.payment_method_data;
        let matches_method = match data {
            api_models::payment_methods::PaymentMethodSessionData::Card(_)
            | api_models::payment_methods::PaymentMethodSessionData::CardWithNoCVC(_) => {
                self.payment_method_type == api_models::enums::PaymentMethod::Card
            }
            api_models::payment_methods::PaymentMethodSessionData::BankDebit(_) => {
                self.payment_method_type == api_models::enums::PaymentMethod::BankDebit
            }
            api_models::payment_methods::PaymentMethodSessionData::Wallet(
                api_models::payment_methods::PaymentMethodSessionWalletData::GooglePay(_),
            ) => {
                self.payment_method_type == api_models::enums::PaymentMethod::Wallet
                    && self.payment_method_subtype
                        == Some(api_models::enums::PaymentMethodType::GooglePay)
            }
            api_models::payment_methods::PaymentMethodSessionData::Wallet(
                api_models::payment_methods::PaymentMethodSessionWalletData::ApplePay(_),
            ) => {
                self.payment_method_type == api_models::enums::PaymentMethod::Wallet
                    && self.payment_method_subtype
                        == Some(api_models::enums::PaymentMethodType::ApplePay)
            }
        };
        utils::when(!matches_method, || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: "Payment method data does not match its type or subtype".to_string(),
            }))
        })?;

        utils::when(
            self.payment_method_type != api_models::enums::PaymentMethod::Card
                && self.payment_method_subtype.is_none(),
            || {
                Err(report!(errors::ApiErrorResponse::MissingRequiredField {
                    field_name: "payment_method_subtype".into()
                }))
            },
        )?;

        Ok(())
    }
}
