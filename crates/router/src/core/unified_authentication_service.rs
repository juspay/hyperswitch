pub mod types;
use std::str::FromStr;

use common_utils::ext_traits::{StringExt, ValueExt};

#[cfg(feature = "v1")]
use crate::routes::webhooks::webhook_routes::MerchantConnectorWebhookUrl;

pub mod utils;
#[cfg(feature = "v1")]
use api_models::authentication::{
    AuthenticationEligibilityCheckData, AuthenticationEligibilityCheckRequest,
    AuthenticationEligibilityCheckResponse, AuthenticationEligibilityCheckResponseData,
    AuthenticationEligibilityRequest, AuthenticationEligibilityResponse,
    AuthenticationRetrieveEligibilityCheckRequest, AuthenticationRetrieveEligibilityCheckResponse,
    AuthenticationSyncPostUpdateRequest, AuthenticationSyncRequest, AuthenticationSyncResponse,
    ClickToPayEligibilityCheckResponseData,
};
use api_models::{
    authentication::{
        AcquirerDetails, AuthenticationAuthenticateRequest, AuthenticationAuthenticateResponse,
        AuthenticationCreateRequest, AuthenticationResponse, AuthenticationSdkNextAction,
        AuthenticationSessionTokenRequest,
    },
    payments::{self, CustomerDetails},
};
#[cfg(feature = "v1")]
use common_utils::{errors::CustomResult, types::AmountConvertor};
use diesel_models::authentication::Authentication;
use error_stack::ResultExt;
#[cfg(feature = "v1")]
use hyperswitch_domain_models::router_request_types::unified_authentication_service::UasAuthenticationResponseData;
use hyperswitch_domain_models::{
    errors::api_error_response::ApiErrorResponse,
    ext_traits::OptionExt,
    payment_method_data,
    router_request_types::{
        authentication::{MessageCategory, PreAuthenticationData},
        unified_authentication_service::{
            AuthenticationInfo, PaymentDetails, ServiceSessionIds, ThreeDsMetaData,
            TransactionDetails, UasAuthenticationRequestData, UasConfirmationRequestData,
            UasPostAuthenticationRequestData, UasPreAuthenticationRequestData,
        },
        BrowserInformation,
    },
    types::{
        UasAuthenticationRouterData, UasPostAuthenticationRouterData,
        UasPreAuthenticationRouterData,
    },
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};

use super::{
    errors::{RouterResponse, RouterResult},
    payments::helpers::MerchantConnectorAccountType,
};
#[cfg(feature = "v1")]
use crate::core::payment_response_hash_key::EffectiveHashKey;
use crate::{
    consts,
    core::{
        authentication::utils as auth_utils,
        configs::dimension_state,
        errors::utils::StorageErrorExt,
        metrics, payment_methods,
        payments::{helpers, validate_customer_details_for_click_to_pay},
        unified_authentication_service::types::{
            AuthSyncStrategy, ClickToPay, ExternalAuthentication, UnifiedAuthenticationService,
            UNIFIED_AUTHENTICATION_SERVICE,
        },
        utils as core_utils,
    },
    db::domain,
    routes::SessionState,
    services::AuthFlow,
    types::{domain::types::AsyncLift, transformers::ForeignTryFrom},
};

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl UnifiedAuthenticationService for ClickToPay {
    fn get_pre_authentication_request_data(
        _payment_method_data: Option<&domain::PaymentMethodData>,
        service_details: Option<payments::CtpServiceDetails>,
        amount: common_utils::types::MinorUnit,
        currency: Option<common_enums::Currency>,
        merchant_details: Option<&hyperswitch_domain_models::router_request_types::unified_authentication_service::MerchantDetails>,
        billing_address: Option<&hyperswitch_domain_models::address::Address>,
        acquirer_bin: Option<String>,
        acquirer_merchant_id: Option<String>,
        _payment_method_type: Option<common_enums::PaymentMethodType>,
        routing_region: Option<common_enums::RoutingRegion>,
        customer_details: Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
    ) -> RouterResult<UasPreAuthenticationRequestData> {
        let domain_service_details = hyperswitch_domain_models::router_request_types::unified_authentication_service::CtpServiceDetails {
            service_session_ids: Some(ServiceSessionIds {
                merchant_transaction_id: service_details
                    .as_ref()
                    .and_then(|details| details.merchant_transaction_id.clone()),
                correlation_id: service_details
                    .as_ref()
                    .and_then(|details| details.correlation_id.clone()),
                x_src_flow_id: service_details
                    .as_ref()
                    .and_then(|details| details.x_src_flow_id.clone()),
            }),
            payment_details: None,
        };

        let transaction_details = TransactionDetails {
            amount: Some(amount),
            currency,
            device_channel: None,
            message_category: None,
            force_3ds_challenge: None,
            psd2_sca_exemption_type: None,
        };

        Ok(UasPreAuthenticationRequestData {
            service_details: Some(domain_service_details),
            transaction_details: Some(transaction_details),
            payment_details: None,
            authentication_info: None,
            merchant_details: merchant_details.cloned(),
            billing_address: billing_address.cloned(),
            acquirer_bin,
            acquirer_merchant_id,
            routing_region,
            customer_details,
        })
    }

    async fn pre_authentication(
        state: &SessionState,
        merchant_id: &common_utils::id_type::MerchantId,
        payment_id: Option<&common_utils::id_type::PaymentId>,
        payment_method_data: Option<&domain::PaymentMethodData>,
        payment_method_type: Option<common_enums::PaymentMethodType>,
        merchant_connector_account: &MerchantConnectorAccountType,
        connector_name: &str,
        authentication_id: &common_utils::id_type::AuthenticationId,
        payment_method: common_enums::PaymentMethod,
        amount: common_utils::types::MinorUnit,
        currency: Option<common_enums::Currency>,
        service_details: Option<payments::CtpServiceDetails>,
        merchant_details: Option<&hyperswitch_domain_models::router_request_types::unified_authentication_service::MerchantDetails>,
        billing_address: Option<&hyperswitch_domain_models::address::Address>,
        acquirer_bin: Option<String>,
        acquirer_merchant_id: Option<String>,
        routing_region: Option<common_enums::RoutingRegion>,
        customer_details: Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
    ) -> RouterResult<UasPreAuthenticationRouterData> {
        let pre_authentication_data = Self::get_pre_authentication_request_data(
            payment_method_data,
            service_details,
            amount,
            currency,
            merchant_details,
            billing_address,
            acquirer_bin,
            acquirer_merchant_id,
            payment_method_type,
            routing_region,
            customer_details,
        )?;

        let pre_auth_router_data: UasPreAuthenticationRouterData =
            utils::construct_uas_router_data(
                state,
                connector_name.to_string(),
                payment_method,
                merchant_id.clone(),
                None,
                pre_authentication_data,
                merchant_connector_account,
                Some(authentication_id.to_owned()),
                payment_id.cloned(),
            )?;

        Box::pin(utils::do_auth_connector_call(
            state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            pre_auth_router_data,
        ))
        .await
    }

    async fn post_authentication(
        state: &SessionState,
        _business_profile: &domain::Profile,
        payment_id: Option<&common_utils::id_type::PaymentId>,
        merchant_connector_account: &MerchantConnectorAccountType,
        connector_name: &str,
        authentication_id: &common_utils::id_type::AuthenticationId,
        payment_method: common_enums::PaymentMethod,
        merchant_id: &common_utils::id_type::MerchantId,
        _authentication: Option<&hyperswitch_domain_models::authentication::Authentication>,
        routing_region: Option<common_enums::RoutingRegion>,
    ) -> RouterResult<UasPostAuthenticationRouterData> {
        let post_authentication_data = UasPostAuthenticationRequestData {
            threeds_server_transaction_id: None,
            routing_region,
        };

        let post_auth_router_data: UasPostAuthenticationRouterData =
            utils::construct_uas_router_data(
                state,
                connector_name.to_string(),
                payment_method,
                merchant_id.clone(),
                None,
                post_authentication_data,
                merchant_connector_account,
                Some(authentication_id.to_owned()),
                payment_id.cloned(),
            )?;

        Box::pin(utils::do_auth_connector_call(
            state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            post_auth_router_data,
        ))
        .await
    }

    async fn confirmation(
        state: &SessionState,
        authentication_id: Option<&common_utils::id_type::AuthenticationId>,
        currency: Option<common_enums::Currency>,
        status: common_enums::AttemptStatus,
        service_details: Option<payments::CtpServiceDetails>,
        merchant_connector_account: &MerchantConnectorAccountType,
        connector_name: &str,
        payment_method: common_enums::PaymentMethod,
        net_amount: common_utils::types::MinorUnit,
        payment_id: Option<&common_utils::id_type::PaymentId>,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> RouterResult<()> {
        let authentication_id = authentication_id
            .ok_or(ApiErrorResponse::InternalServerError)
            .attach_printable("Missing authentication id in tracker")?;

        let currency = currency.ok_or(ApiErrorResponse::MissingRequiredField {
            field_name: "currency".into(),
        })?;

        let current_time = common_utils::date_time::date_as_yyyymmddthhmmssmmmz()
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get current time")?;

        let payment_attempt_status = status;

        let (checkout_event_status, confirmation_reason) =
            utils::get_checkout_event_status_and_reason(payment_attempt_status);

        let click_to_pay_details = service_details.clone();

        let authentication_confirmation_data = UasConfirmationRequestData {
            x_src_flow_id: click_to_pay_details
                .as_ref()
                .and_then(|details| details.x_src_flow_id.clone()),
            transaction_amount: net_amount,
            transaction_currency: currency,
            checkout_event_type: Some("01".to_string()), // hardcoded to '01' since only authorise flow is implemented
            checkout_event_status: checkout_event_status.clone(),
            confirmation_status: checkout_event_status.clone(),
            confirmation_reason,
            confirmation_timestamp: Some(current_time),
            network_authorization_code: Some("01".to_string()), // hardcoded to '01' since only authorise flow is implemented
            network_transaction_identifier: Some("mastercard".to_string()), // hardcoded to 'mastercard' since only mastercard has confirmation flow requirement
            correlation_id: click_to_pay_details
                .clone()
                .and_then(|details| details.correlation_id),
            merchant_transaction_id: click_to_pay_details
                .and_then(|details| details.merchant_transaction_id),
        };

        let authentication_confirmation_router_data : hyperswitch_domain_models::types::UasAuthenticationConfirmationRouterData = utils::construct_uas_router_data(
            state,
            connector_name.to_string(),
            payment_method,
            merchant_id.clone(),
            None,
            authentication_confirmation_data,
            merchant_connector_account,
            Some(authentication_id.to_owned()),
            payment_id.cloned(),
        )?;

        Box::pin(utils::do_auth_connector_call(
            state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            authentication_confirmation_router_data,
        ))
        .await
        .ok(); // marking this as .ok() since this is not a required step at our end for completing the transaction

        Ok(())
    }
}

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl UnifiedAuthenticationService for ExternalAuthentication {
    fn get_pre_authentication_request_data(
        payment_method_data: Option<&domain::PaymentMethodData>,
        _service_details: Option<payments::CtpServiceDetails>,
        amount: common_utils::types::MinorUnit,
        currency: Option<common_enums::Currency>,
        merchant_details: Option<&hyperswitch_domain_models::router_request_types::unified_authentication_service::MerchantDetails>,
        billing_address: Option<&hyperswitch_domain_models::address::Address>,
        acquirer_bin: Option<String>,
        acquirer_merchant_id: Option<String>,
        payment_method_type: Option<common_enums::PaymentMethodType>,
        routing_region: Option<common_enums::RoutingRegion>,
        customer_details: Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
    ) -> RouterResult<UasPreAuthenticationRequestData> {
        let payment_method_data = payment_method_data
            .ok_or(ApiErrorResponse::InternalServerError)
            .attach_printable("payment_method_data is missing")?;
        let payment_details =
            if let payment_method_data::PaymentMethodData::Card(card) = payment_method_data {
                Some(PaymentDetails {
                    pan: card.card_number.clone(),
                    digital_card_id: None,
                    payment_data_type: payment_method_type,
                    encrypted_src_card_details: None,
                    card_expiry_month: card.card_exp_month.clone(),
                    card_expiry_year: card.card_exp_year.clone(),
                    cardholder_name: card.card_holder_name.clone(),
                    card_token_number: None,
                    account_type: payment_method_type,
                    card_cvc: Some(card.card_cvc.clone()),
                })
            } else {
                None
            };
        let transaction_details = TransactionDetails {
            amount: Some(amount),
            currency,
            device_channel: None,
            message_category: None,
            force_3ds_challenge: None,
            psd2_sca_exemption_type: None,
        };

        Ok(UasPreAuthenticationRequestData {
            service_details: None,
            transaction_details: Some(transaction_details),
            payment_details,
            authentication_info: None,
            merchant_details: merchant_details.cloned(),
            billing_address: billing_address.cloned(),
            acquirer_bin,
            acquirer_merchant_id,
            routing_region,
            customer_details,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn pre_authentication(
        state: &SessionState,
        merchant_id: &common_utils::id_type::MerchantId,
        payment_id: Option<&common_utils::id_type::PaymentId>,
        payment_method_data: Option<&domain::PaymentMethodData>,
        payment_method_type: Option<common_enums::PaymentMethodType>,
        merchant_connector_account: &MerchantConnectorAccountType,
        connector_name: &str,
        authentication_id: &common_utils::id_type::AuthenticationId,
        payment_method: common_enums::PaymentMethod,
        amount: common_utils::types::MinorUnit,
        currency: Option<common_enums::Currency>,
        service_details: Option<payments::CtpServiceDetails>,
        merchant_details: Option<&hyperswitch_domain_models::router_request_types::unified_authentication_service::MerchantDetails>,
        billing_address: Option<&hyperswitch_domain_models::address::Address>,
        acquirer_bin: Option<String>,
        acquirer_merchant_id: Option<String>,
        routing_region: Option<common_enums::RoutingRegion>,
        customer_details: Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
    ) -> RouterResult<UasPreAuthenticationRouterData> {
        let pre_authentication_data = Self::get_pre_authentication_request_data(
            payment_method_data,
            service_details,
            amount,
            currency,
            merchant_details,
            billing_address,
            acquirer_bin,
            acquirer_merchant_id,
            payment_method_type,
            routing_region,
            customer_details,
        )?;

        let pre_auth_router_data: UasPreAuthenticationRouterData =
            utils::construct_uas_router_data(
                state,
                connector_name.to_string(),
                payment_method,
                merchant_id.clone(),
                None,
                pre_authentication_data,
                merchant_connector_account,
                Some(authentication_id.to_owned()),
                payment_id.cloned(),
            )?;

        Box::pin(utils::do_auth_connector_call(
            state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            pre_auth_router_data,
        ))
        .await
    }

    fn get_authentication_request_data(
        browser_details: Option<BrowserInformation>,
        amount: Option<common_utils::types::MinorUnit>,
        currency: Option<common_enums::Currency>,
        message_category: MessageCategory,
        device_channel: payments::DeviceChannel,
        authentication: hyperswitch_domain_models::authentication::Authentication,
        return_url: Option<Secret<String>>,
        sdk_information: Option<payments::SdkInformation>,
        threeds_method_comp_ind: payments::ThreeDsCompletionIndicator,
        email: Option<common_utils::pii::Email>,
        webhook_url: Secret<String>,
        force_3ds_challenge: Option<bool>,
        psd2_sca_exemption_type: Option<common_enums::ScaExemptionType>,
        routing_region: Option<common_enums::RoutingRegion>,
        customer_details: Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
    ) -> RouterResult<UasAuthenticationRequestData> {
        Ok(UasAuthenticationRequestData {
            browser_details,
            transaction_details: TransactionDetails {
                amount,
                currency,
                device_channel: Some(device_channel),
                message_category: Some(message_category),
                force_3ds_challenge,
                psd2_sca_exemption_type,
            },
            pre_authentication_data: PreAuthenticationData {
                threeds_server_transaction_id: authentication.threeds_server_transaction_id.ok_or(
                    ApiErrorResponse::MissingRequiredField {
                        field_name: "authentication.threeds_server_transaction_id".into(),
                    },
                )?,
                message_version: authentication.message_version.ok_or(
                    ApiErrorResponse::MissingRequiredField {
                        field_name: "authentication.message_version".into(),
                    },
                )?,
                acquirer_bin: authentication.acquirer_bin,
                acquirer_merchant_id: authentication.acquirer_merchant_id,
                acquirer_country_code: authentication.acquirer_country_code,
                connector_metadata: authentication.connector_metadata,
            },
            return_url,
            sdk_information,
            email,
            threeds_method_comp_ind,
            webhook_url,
            authentication_info: None,
            routing_region,
            customer_details,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn authentication(
        state: &SessionState,
        business_profile: &domain::Profile,
        payment_method: &common_enums::PaymentMethod,
        browser_details: Option<BrowserInformation>,
        amount: Option<common_utils::types::MinorUnit>,
        currency: Option<common_enums::Currency>,
        message_category: MessageCategory,
        device_channel: payments::DeviceChannel,
        authentication: hyperswitch_domain_models::authentication::Authentication,
        return_url: Option<Secret<String>>,
        sdk_information: Option<payments::SdkInformation>,
        threeds_method_comp_ind: payments::ThreeDsCompletionIndicator,
        email: Option<common_utils::pii::Email>,
        webhook_url: Secret<String>,
        merchant_connector_account: &MerchantConnectorAccountType,
        connector_name: &str,
        payment_id: Option<common_utils::id_type::PaymentId>,
        force_3ds_challenge: Option<bool>,
        psd2_sca_exemption_type: Option<common_enums::ScaExemptionType>,
        routing_region: Option<common_enums::RoutingRegion>,
        customer_details: Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
    ) -> RouterResult<UasAuthenticationRouterData> {
        let authentication_data =
            <Self as UnifiedAuthenticationService>::get_authentication_request_data(
                browser_details,
                amount,
                currency,
                message_category,
                device_channel,
                authentication.clone(),
                return_url,
                sdk_information,
                threeds_method_comp_ind,
                email,
                webhook_url,
                force_3ds_challenge,
                psd2_sca_exemption_type,
                routing_region,
                customer_details,
            )?;
        let auth_router_data: UasAuthenticationRouterData = utils::construct_uas_router_data(
            state,
            connector_name.to_string(),
            payment_method.to_owned(),
            business_profile.merchant_id.clone(),
            None,
            authentication_data,
            merchant_connector_account,
            Some(authentication.authentication_id.to_owned()),
            payment_id,
        )?;

        Box::pin(utils::do_auth_connector_call(
            state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            auth_router_data,
        ))
        .await
    }

    fn get_post_authentication_request_data(
        authentication: Option<hyperswitch_domain_models::authentication::Authentication>,
        routing_region: Option<common_enums::RoutingRegion>,
    ) -> RouterResult<UasPostAuthenticationRequestData> {
        Ok(UasPostAuthenticationRequestData {
            // authentication.threeds_server_transaction_id is mandatory for post-authentication in ExternalAuthentication
            threeds_server_transaction_id: Some(
                authentication
                    .and_then(|auth| auth.threeds_server_transaction_id)
                    .ok_or(ApiErrorResponse::MissingRequiredField {
                        field_name: "authentication.threeds_server_transaction_id".into(),
                    })?,
            ),
            routing_region,
        })
    }

    async fn post_authentication(
        state: &SessionState,
        business_profile: &domain::Profile,
        payment_id: Option<&common_utils::id_type::PaymentId>,
        merchant_connector_account: &MerchantConnectorAccountType,
        connector_name: &str,
        authentication_id: &common_utils::id_type::AuthenticationId,
        payment_method: common_enums::PaymentMethod,
        _merchant_id: &common_utils::id_type::MerchantId,
        authentication: Option<&hyperswitch_domain_models::authentication::Authentication>,
        routing_region: Option<common_enums::RoutingRegion>,
    ) -> RouterResult<UasPostAuthenticationRouterData> {
        let authentication_data =
            <Self as UnifiedAuthenticationService>::get_post_authentication_request_data(
                authentication.cloned(),
                routing_region,
            )?;
        let auth_router_data: UasPostAuthenticationRouterData = utils::construct_uas_router_data(
            state,
            connector_name.to_string(),
            payment_method,
            business_profile.merchant_id.clone(),
            None,
            authentication_data,
            merchant_connector_account,
            Some(authentication_id.clone()),
            payment_id.cloned(),
        )?;

        Box::pin(utils::do_auth_connector_call(
            state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            auth_router_data,
        ))
        .await
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn create_new_authentication(
    state: &SessionState,
    merchant_id: common_utils::id_type::MerchantId,
    authentication_connector: Option<String>,
    profile_id: common_utils::id_type::ProfileId,
    payment_id: Option<common_utils::id_type::PaymentId>,
    merchant_connector_id: Option<common_utils::id_type::MerchantConnectorAccountId>,
    authentication_id: &common_utils::id_type::AuthenticationId,
    service_details: Option<payments::CtpServiceDetails>,
    authentication_status: common_enums::AuthenticationStatus,
    network_token: Option<payment_method_data::NetworkTokenData>,
    organization_id: common_utils::id_type::OrganizationId,
    force_3ds_challenge: Option<bool>,
    psd2_sca_exemption_type: Option<common_enums::ScaExemptionType>,
    acquirer_bin: Option<String>,
    acquirer_merchant_id: Option<String>,
    acquirer_country_code: Option<String>,
    amount: Option<common_utils::types::MinorUnit>,
    currency: Option<common_enums::Currency>,
    return_url: Option<Secret<String>>,
    profile_acquirer_id: Option<common_utils::id_type::ProfileAcquirerId>,
    customer_details: Option<common_utils::encryption::Encryption>,
    processor: &domain::Processor,
    initiator: Option<&domain::Initiator>,
) -> RouterResult<hyperswitch_domain_models::authentication::Authentication> {
    let service_details_value = service_details
        .map(serde_json::to_value)
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable(
            "unable to parse service details into json value while inserting to DB",
        )?;
    let authentication_client_secret = Some(common_utils::generate_id_with_default_len(&format!(
        "{}_secret",
        authentication_id.get_string_repr()
    )));

    let key_manager_state = (state).into();

    let current_time = common_utils::date_time::now();

    let new_authentication = hyperswitch_domain_models::authentication::Authentication {
        authentication_id: authentication_id.clone(),
        merchant_id,
        authentication_connector,
        connector_authentication_id: None,
        authentication_data: None,
        payment_method_id: "".to_string(),
        authentication_type: None,
        authentication_status,
        authentication_lifecycle_status: common_enums::AuthenticationLifecycleStatus::Unused,
        created_at: current_time,
        modified_at: current_time,
        error_message: None,
        error_code: None,
        connector_metadata: None,
        maximum_supported_version: None,
        threeds_server_transaction_id: None,
        cavv: None,
        authentication_flow_type: None,
        message_version: None,
        eci: network_token.and_then(|data| data.eci),
        trans_status: None,
        acquirer_bin,
        acquirer_merchant_id,
        three_ds_method_data: None,
        three_ds_method_url: None,
        acs_url: None,
        challenge_request: None,
        acs_reference_number: None,
        acs_trans_id: None,
        acs_signed_content: None,
        profile_id,
        payment_id,
        merchant_connector_id,
        ds_trans_id: None,
        directory_server_id: None,
        acquirer_country_code,
        organization_id,
        mcc: None,
        amount,
        currency,
        billing_country: None,
        shipping_country: None,
        issuer_country: None,
        earliest_supported_version: None,
        latest_supported_version: None,
        platform: None,
        device_type: None,
        device_brand: None,
        device_os: None,
        device_display: None,
        browser_name: None,
        browser_version: None,
        issuer_id: None,
        scheme_name: None,
        exemption_requested: Some(psd2_sca_exemption_type.is_some()),
        exemption_accepted: None,
        service_details: service_details_value,
        authentication_client_secret,
        force_3ds_challenge,
        psd2_sca_exemption_type,
        return_url,
        billing_address: None,
        shipping_address: None,
        browser_info: None,
        email: None,
        profile_acquirer_id,
        challenge_code: None,
        challenge_cancel: None,
        challenge_code_reason: None,
        message_extension: None,
        challenge_request_key: None,
        customer_details,
        merchant_country_code: None,
        processor_merchant_id: Some(processor.get_account().get_id().clone()),
        created_by: initiator.and_then(|initiator| initiator.to_created_by()),
        // Seed with the configured scheme; the insert layer overwrites with the decided one.
        updated_by: Some(processor.get_account().storage_scheme.to_string()),
    };

    state
        .store
        .insert_authentication(
            &key_manager_state,
            processor.get_key_store(),
            new_authentication,
            processor.get_account().storage_scheme,
        )
        .await
        .to_duplicate_response(ApiErrorResponse::GenericDuplicateError {
            message: format!(
                "Authentication with authentication_id {} already exists",
                authentication_id.get_string_repr()
            ),
        })
}

// Modular authentication
#[cfg(feature = "v1")]
pub async fn authentication_create_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<common_utils::id_type::ProfileId>,
    req: AuthenticationCreateRequest,
) -> RouterResponse<AuthenticationResponse> {
    let processor_merchant_account = platform.get_processor().get_account();
    let processor_merchant_id = processor_merchant_account.get_id();
    let key_manager_state = (&state).into();
    let business_profile = core_utils::get_profile_from_business_details(
        None,
        None,
        platform.get_processor(),
        req.profile_id
            .as_ref()
            .or(profile_id_from_auth_layer.as_ref()),
        state.accounts_store.as_ref(),
    )
    .await?;
    core_utils::validate_profile_id_from_auth_layer(profile_id_from_auth_layer, &business_profile)?;
    let profile_id = business_profile.get_id().to_owned();
    let organization_id = processor_merchant_account.organization_id.clone();
    let authentication_id = common_utils::id_type::AuthenticationId::generate_authentication_id(
        consts::AUTHENTICATION_ID_PREFIX,
    );

    let force_3ds_challenge = Some(
        req.force_3ds_challenge
            .unwrap_or(business_profile.force_3ds_challenge),
    );

    // Priority logic: Use acquirer_details from request if explicitly supplied.
    // If profile_acquirer_id is provided instead, we defer acquirer resolution to
    // authentication_eligibility_core where the card network becomes available via the card number.
    let (acquirer_bin, acquirer_merchant_id, acquirer_country_code) =
        if let Some(acquirer_details) = &req.acquirer_details {
            (
                acquirer_details.acquirer_bin.clone(),
                acquirer_details.acquirer_merchant_id.clone(),
                acquirer_details.merchant_country_code.clone(),
            )
        } else {
            // profile_acquirer_id path: do NOT resolve here — network is unknown.
            // The profile_acquirer_id is saved on the Authentication record and resolved later.
            (None, None, None)
        };

    let customer_details = req
        .customer_details
        .clone()
        .async_lift(|customer_details| async {
            domain::types::crypto_operation(
                &key_manager_state,
                common_utils::type_name!(Authentication),
                domain::types::CryptoOperation::EncryptOptional(
                    customer_details
                        .map(|details| {
                            common_utils::ext_traits::Encode::encode_to_value(&details)
                                .map(Secret::<serde_json::Value>::new)
                                .change_context(ApiErrorResponse::InternalServerError)
                                .attach_printable(
                                    "Unable to encode customer details to serde_json::Value",
                                )
                        })
                        .transpose()?,
                ),
                common_utils::types::keymanager::Identifier::Merchant(
                    platform.get_processor().get_key_store().merchant_id.clone(),
                ),
                platform.get_processor().get_key_store().key.peek(),
            )
            .await
            .and_then(|val| val.try_into_optionaloperation())
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt customer details")
        })
        .await?;

    let new_authentication = create_new_authentication(
        &state,
        processor_merchant_id.clone(),
        req.authentication_connector
            .map(|connector| connector.to_string()),
        profile_id.clone(),
        None,
        None,
        &authentication_id,
        None,
        common_enums::AuthenticationStatus::Started,
        None,
        organization_id,
        force_3ds_challenge,
        req.psd2_sca_exemption_type,
        acquirer_bin,
        acquirer_merchant_id,
        acquirer_country_code,
        Some(req.amount),
        Some(req.currency),
        req.return_url
            .map(|url| Secret::new(url.peek().to_string())),
        req.profile_acquirer_id.clone(),
        customer_details
            .clone()
            .map(common_utils::encryption::Encryption::from),
        platform.get_processor(),
        platform.get_initiator(),
    )
    .await?;

    let acquirer_details = Some(AcquirerDetails {
        acquirer_bin: new_authentication.acquirer_bin.clone(),
        acquirer_merchant_id: new_authentication.acquirer_merchant_id.clone(),
        merchant_country_code: new_authentication.acquirer_country_code.clone(),
    });

    let amount = new_authentication
        .amount
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("amount failed to get amount from authentication table")?;
    let currency = new_authentication
        .currency
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("currency failed to get currency from authentication table")?;

    let customer_details = get_customer_data_from_authentication(
        &key_manager_state,
        platform.get_processor().get_key_store(),
        &new_authentication,
    )
    .await?;

    let response = AuthenticationResponse::foreign_try_from((
        new_authentication.clone(),
        amount,
        currency,
        profile_id,
        acquirer_details,
        new_authentication.profile_acquirer_id,
        customer_details,
        req.customer_details.and_then(|details| details.id.clone()),
    ))?;

    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        response,
    ))
}

/// Decrypts and parses the customer details stored on an authentication record.
async fn get_customer_data_from_authentication(
    key_manager_state: &common_utils::types::keymanager::KeyManagerState,
    key_store: &domain::MerchantKeyStore,
    authentication: &hyperswitch_domain_models::authentication::Authentication,
) -> RouterResult<Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>> {
    authentication
        .customer_details
        .clone()
        .async_lift(|inner| async {
            domain::types::crypto_operation::<serde_json::Value, hyperswitch_masking::WithType>(
                key_manager_state,
                common_utils::type_name!(Authentication),
                domain::types::CryptoOperation::DecryptOptional(inner),
                common_utils::types::keymanager::Identifier::Merchant(
                    key_store.merchant_id.clone(),
                ),
                key_store.key.peek(),
            )
            .await
            .and_then(|val| val.try_into_optionaloperation())
        })
        .await
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to decrypt customer details from authentication table")?
        .map(|inner| inner.parse_value("CustomerData"))
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Error while parsing customer data from authentication table")
}

impl
    ForeignTryFrom<(
        hyperswitch_domain_models::authentication::Authentication,
        common_utils::types::MinorUnit,
        common_enums::Currency,
        common_utils::id_type::ProfileId,
        Option<AcquirerDetails>,
        Option<common_utils::id_type::ProfileAcquirerId>,
        Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
        Option<common_utils::id_type::CustomerId>,
    )> for AuthenticationResponse
{
    type Error = error_stack::Report<ApiErrorResponse>;
    fn foreign_try_from(
        (
            authentication,
            amount,
            currency,
            profile_id,
            acquirer_details,
            profile_acquirer_id,
            customer_data,
            customer_id,
        ): (
            hyperswitch_domain_models::authentication::Authentication,
            common_utils::types::MinorUnit,
            common_enums::Currency,
            common_utils::id_type::ProfileId,
            Option<AcquirerDetails>,
            Option<common_utils::id_type::ProfileAcquirerId>,
            Option<hyperswitch_domain_models::payments::payment_intent::CustomerData>,
            Option<common_utils::id_type::CustomerId>,
        ),
    ) -> Result<Self, Self::Error> {
        let authentication_connector = authentication
            .authentication_connector
            .map(|connector| common_enums::AuthenticationConnectors::from_str(&connector))
            .transpose()
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Incorrect authentication connector stored in table")?;

        let customer_details = if let Some(details) = customer_data {
            let customer_id = customer_id
                .as_ref()
                .ok_or(ApiErrorResponse::InternalServerError)
                .attach_printable("Customer id not found in authentication create request")?;
            Some(CustomerDetails {
                id: Some(customer_id.clone()),
                name: details.name,
                email: details.email,
                phone: details.phone,
                phone_country_code: details.phone_country_code,
                tax_registration_id: details.tax_registration_id,
                document_details: details.customer_document_details,
                date_of_birth: details.date_of_birth,
            })
        } else {
            None
        };

        Ok(Self {
            authentication_id: authentication.authentication_id,
            client_secret: authentication.authentication_client_secret.map(Secret::new),
            amount,
            currency,
            force_3ds_challenge: authentication.force_3ds_challenge,
            merchant_id: authentication.merchant_id,
            status: authentication.authentication_status,
            authentication_connector,
            return_url: authentication.return_url,
            created_at: Some(authentication.created_at),
            error_code: authentication.error_code,
            error_message: authentication.error_message,
            profile_id: Some(profile_id),
            psd2_sca_exemption_type: authentication.psd2_sca_exemption_type,
            acquirer_details,
            profile_acquirer_id,
            customer_details,
        })
    }
}

#[cfg(feature = "v1")]
impl
    ForeignTryFrom<(
        hyperswitch_domain_models::authentication::Authentication,
        api_models::authentication::NextAction,
        common_utils::id_type::ProfileId,
        Option<payments::Address>,
        Option<payments::Address>,
        Option<payments::BrowserInformation>,
        common_utils::crypto::OptionalEncryptableEmail,
    )> for AuthenticationEligibilityResponse
{
    type Error = error_stack::Report<ApiErrorResponse>;
    fn foreign_try_from(
        (authentication, next_action, profile_id, billing, shipping, browser_information, email): (
            hyperswitch_domain_models::authentication::Authentication,
            api_models::authentication::NextAction,
            common_utils::id_type::ProfileId,
            Option<payments::Address>,
            Option<payments::Address>,
            Option<payments::BrowserInformation>,
            common_utils::crypto::OptionalEncryptableEmail,
        ),
    ) -> Result<Self, Self::Error> {
        let authentication_connector = authentication
            .authentication_connector
            .map(|connector| common_enums::AuthenticationConnectors::from_str(&connector))
            .transpose()
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Incorrect authentication connector stored in table")?;
        let three_ds_method_url = authentication
            .three_ds_method_url
            .map(|url| url::Url::parse(&url))
            .transpose()
            .map_err(error_stack::Report::from)
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to parse three_ds_method_url")?;

        let three_ds_data = Some(api_models::authentication::ThreeDsData {
            three_ds_server_transaction_id: authentication.threeds_server_transaction_id,
            maximum_supported_3ds_version: authentication.maximum_supported_version,
            connector_authentication_id: authentication.connector_authentication_id,
            three_ds_method_data: authentication.three_ds_method_data,
            three_ds_method_url,
            message_version: authentication.message_version,
            directory_server_id: authentication.directory_server_id,
        });
        let acquirer_details = AcquirerDetails {
            acquirer_bin: authentication.acquirer_bin,
            acquirer_merchant_id: authentication.acquirer_merchant_id,
            merchant_country_code: authentication.acquirer_country_code,
        };
        Ok(Self {
            authentication_id: authentication.authentication_id,
            next_action,
            status: authentication.authentication_status,
            eligibility_response_params: three_ds_data
                .map(api_models::authentication::EligibilityResponseParams::ThreeDsData),
            connector_metadata: authentication.connector_metadata,
            profile_id,
            error_message: authentication.error_message,
            error_code: authentication.error_code,
            billing,
            shipping,
            authentication_connector,
            browser_information,
            email,
            acquirer_details: Some(acquirer_details),
        })
    }
}

#[cfg(feature = "v1")]
pub async fn authentication_eligibility_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<common_utils::id_type::ProfileId>,
    req: AuthenticationEligibilityRequest,
    authentication_id: common_utils::id_type::AuthenticationId,
) -> RouterResponse<AuthenticationEligibilityResponse> {
    let processor_merchant_account = platform.get_processor().get_account();
    let key_manager_state = (&state).into();
    let processor_merchant_id = processor_merchant_account.get_id();
    let db = &*state.store;
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_organization_id(processor_merchant_account.organization_id.clone());

    let authentication = db
        .find_authentication_by_processor_merchant_id_authentication_id(
            processor_merchant_id,
            &authentication_id,
            platform.get_processor().get_key_store(),
            &key_manager_state,
            processor_merchant_account.storage_scheme,
        )
        .await
        .to_not_found_response(ApiErrorResponse::AuthenticationNotFound {
            id: authentication_id.get_string_repr().to_owned(),
        })?;

    core_utils::validate_profile_id_from_auth_layer(profile_id_from_auth_layer, &authentication)?;

    req.client_secret
        .clone()
        .map(|client_secret| {
            utils::authenticate_authentication_client_secret_and_check_expiry(
                client_secret.peek(),
                &authentication,
            )
        })
        .transpose()?;

    ensure_not_terminal_status(authentication.trans_status.clone())?;

    common_utils::fp_utils::when(
        req.profile_id
            .as_ref()
            .is_some_and(|profile_id| profile_id != &authentication.profile_id),
        || {
            Err(error_stack::report!(ApiErrorResponse::InvalidRequestData {
                message: "profile_id must match the authentication's profile_id".to_owned(),
            }))
        },
    )?;

    let business_profile = core_utils::get_profile_from_business_details(
        None,
        None,
        platform.get_processor(),
        Some(&authentication.profile_id),
        state.accounts_store.as_ref(),
    )
    .await?;
    let profile_id = business_profile.get_id().to_owned();

    let (authentication_connector, three_ds_connector_account) =
        auth_utils::get_authentication_connector_data(
            &state,
            platform.get_processor(),
            &business_profile,
            authentication.authentication_connector.clone(),
        )
        .await?;

    let notification_url = match authentication.return_url {
        Some(ref url) => Some(
            url::Url::parse(url.peek())
                .change_context(ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to parse return url")?,
        ),
        None => Some(url::Url::parse(&format!(
            "{base_url}/authentication/{merchant_id}/{authentication_id}/redirect",
            base_url = state.base_url,
            merchant_id = processor_merchant_id.get_string_repr(),
            authentication_id = authentication_id.get_string_repr()
        )))
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to parse notification url")?,
    };

    let authentication_connector_name = authentication_connector.to_string();

    let payment_method_data = domain::PaymentMethodData::from(req.payment_method_data.clone());

    let amount = authentication
        .amount
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("no amount found in authentication table")?;

    let (acquirer_bin, acquirer_merchant_id, acquirer_country_code, merchant_name) =
        if authentication.acquirer_bin.is_none() || authentication.acquirer_merchant_id.is_none() {
            // Determine the card network for bucket resolution.
            let mut card_network = match &payment_method_data {
                domain::PaymentMethodData::Card(card) => card.card_network.clone(),
                domain::PaymentMethodData::CardWithOptionalCVC(card) => card.card_network.clone(),
                domain::PaymentMethodData::CardWithNetworkTokenDetails(card) => {
                    card.card_details.card_network.clone()
                }
                domain::PaymentMethodData::CardDetailsForNetworkTransactionId(card) => {
                    card.card_network.clone()
                }
                _ => None,
            };

            if card_network.is_none() {
                let card_isin = match &payment_method_data {
                    domain::PaymentMethodData::Card(card) => Some(card.card_number.get_card_isin()),
                    domain::PaymentMethodData::CardWithOptionalCVC(card) => {
                        Some(card.card_number.get_card_isin())
                    }
                    domain::PaymentMethodData::CardWithNetworkTokenDetails(card) => {
                        Some(card.card_details.card_number.get_card_isin())
                    }
                    domain::PaymentMethodData::CardDetailsForNetworkTransactionId(card) => {
                        Some(card.card_number.get_card_isin())
                    }
                    _ => None,
                };

                if let Some(isin) = card_isin {
                    if let Ok(Some(card_info)) = db.get_card_info(&isin).await {
                        card_network = card_info.card_network;
                    }
                }
            }

            let card_network = card_network
                .get_required_value("card_network")
                .change_context(ApiErrorResponse::MissingRequiredField {
                    field_name: "card_network".into(),
                })
                .attach_printable("Card network is mandatory for resolving acquirer details")?;

            // Priority for bucket resolution:
            // 1. profile_acquirer_id from eligibility request.
            // 2. profile_acquirer_id from authentication record (DB).
            // 3. Fallback to default bucket ONLY IF neither of the above are provided.
            let bucket_id = authentication.profile_acquirer_id.as_ref();

            let acquirer_details = match bucket_id {
                Some(acquirer_id) => Some(business_profile
                    .get_acquirer_details_for_profile_acquirer(acquirer_id, card_network.clone())
                    .ok_or_else(|| {
                        error_stack::report!(ApiErrorResponse::GenericNotFoundError {
                            message: format!(
                                "Configuration for network {} not found for bucket {}",
                                card_network,
                                acquirer_id.get_string_repr()
                            ),
                        })
                        .attach_printable(
                            "The requested profile acquirer bucket does not contain the required card network configuration",
                        )
                    })?),
                // Ignoring this error as merchant can also configure acquirer details on authentication connector side as well.
                None => business_profile
                    .get_default_acquirer_details_from_network(card_network.clone())
                    .ok_or_else(|| {
                        router_env::logger::error!("Default Acquirer configuration not found for network {}", card_network)
                    }).ok(),
            };

            // If we resolved acquirer details from a bucket, persist them to the authentication record.
            let key_manager_state_ref = &key_manager_state;
            db.update_authentication_by_processor_merchant_id_authentication_id(
                authentication.clone(),
                hyperswitch_domain_models::authentication::AuthenticationUpdate::AcquirerDetailsUpdate {
                    acquirer_bin: acquirer_details.as_ref().and_then(|d| d.acquirer_bin.clone()),
                    acquirer_merchant_id: acquirer_details.as_ref().and_then(|d| d.acquirer_assigned_merchant_id.clone()),
                    acquirer_country_code: acquirer_details.as_ref().and_then(|d| d.acquirer_country_code.clone()),
                    updated_by: processor_merchant_account.storage_scheme.to_string(),
                },
                platform.get_processor().get_key_store(),
                key_manager_state_ref,
                processor_merchant_account.storage_scheme,
            )
            .await
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to persist resolved acquirer details to authentication record")?;

            (
                acquirer_details
                    .as_ref()
                    .and_then(|d| d.acquirer_bin.clone()),
                acquirer_details
                    .as_ref()
                    .and_then(|d| d.acquirer_assigned_merchant_id.clone()),
                acquirer_details
                    .as_ref()
                    .and_then(|d| d.acquirer_country_code.clone()),
                acquirer_details
                    .as_ref()
                    .and_then(|d| d.merchant_name.clone()),
            )
        } else {
            (
                authentication.acquirer_bin.clone(),
                authentication.acquirer_merchant_id.clone(),
                authentication.acquirer_country_code.clone(),
                None,
            )
        };

    let metadata: Option<ThreeDsMetaData> = three_ds_connector_account
        .get_metadata()
        .map(|metadata| {
            metadata
                .expose()
                .parse_value("ThreeDsMetaData")
                .inspect_err(|err| {
                    router_env::logger::warn!(parsing_error=?err,"Error while parsing ThreeDsMetaData");
                })
        })
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)?;

    let merchant_country_code = business_profile
        .merchant_country_code
        .or(acquirer_country_code.map(common_types::payments::MerchantCountryCode::new));
    let merchant_category_code = business_profile.merchant_category_code.or(metadata
        .clone()
        .and_then(|metadata| metadata.merchant_category_code));

    let merchant_details = Some(hyperswitch_domain_models::router_request_types::unified_authentication_service::MerchantDetails {
        merchant_id: Some(authentication.merchant_id.get_string_repr().to_string()),
        merchant_name: req.merchant_name.clone().or(merchant_name.or(metadata.clone().and_then(|metadata| metadata.merchant_name))),
        merchant_category_code: merchant_category_code.clone(),
        endpoint_prefix: metadata.clone().and_then(|metadata| metadata.endpoint_prefix),
        three_ds_requestor_url: business_profile.authentication_connector_details.as_ref().map(|details| details.three_ds_requestor_url.clone()),
        three_ds_requestor_id: metadata.clone().and_then(|metadata| metadata.three_ds_requestor_id),
        three_ds_requestor_name: metadata.clone().and_then(|metadata| metadata.three_ds_requestor_name),
        merchant_country_code: merchant_country_code.clone(),
        notification_url: notification_url.map(Into::into),
        webhook_url:None
    });

    let domain_address = req
        .billing
        .clone()
        .map(hyperswitch_domain_models::address::Address::from);
    let routing_region = utils::fetch_routing_region_for_uas(&state, &dimensions).await;

    let customer_details = get_customer_data_from_authentication(
        &key_manager_state,
        platform.get_processor().get_key_store(),
        &authentication,
    )
    .await?;

    let pre_auth_response =
        <ExternalAuthentication as UnifiedAuthenticationService>::pre_authentication(
            &state,
            processor_merchant_id,
            None,
            Some(&payment_method_data),
            req.payment_method_type,
            &three_ds_connector_account,
            &authentication_connector_name,
            &authentication_id,
            req.payment_method,
            amount,
            authentication.currency,
            None,
            merchant_details.as_ref(),
            domain_address.as_ref(),
            // Prefer the freshly-resolved acquirer_bin; fall back to what was already in DB.
            acquirer_bin.or_else(|| authentication.acquirer_bin.clone()),
            // Prefer the freshly-resolved acquirer_merchant_id; fall back to DB value.
            acquirer_merchant_id.or_else(|| authentication.acquirer_merchant_id.clone()),
            Some(routing_region),
            customer_details,
        )
        .await?;

    let domain_billing_address = req
        .billing
        .clone()
        .map(hyperswitch_domain_models::address::Address::from);
    let domain_shipping_address = req
        .shipping
        .clone()
        .map(hyperswitch_domain_models::address::Address::from);
    let updated_authentication = Box::pin(utils::external_authentication_update_trackers(
        &state,
        pre_auth_response,
        authentication.clone(),
        None,
        platform.get_processor().get_key_store(),
        domain_billing_address,
        domain_shipping_address,
        req.email.clone(),
        req.browser_information.clone(),
        None,
        merchant_category_code,
        merchant_country_code.clone(),
        processor_merchant_account.storage_scheme,
    ))
    .await?;

    let response = AuthenticationEligibilityResponse::foreign_try_from((
        updated_authentication.clone(),
        req.get_next_action_api(
            state.base_url,
            authentication_id.get_string_repr().to_string(),
        )
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to get next action api")?,
        profile_id,
        req.get_billing_address(),
        req.get_shipping_address(),
        req.get_browser_information(),
        updated_authentication.email,
    ))?;

    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        response,
    ))
}

#[cfg(feature = "v1")]
pub async fn authentication_authenticate_core(
    state: SessionState,
    platform: domain::Platform,
    req: AuthenticationAuthenticateRequest,
    auth_flow: AuthFlow,
) -> RouterResponse<AuthenticationAuthenticateResponse> {
    let authentication_id = req.authentication_id.clone();
    let processor_merchant_account = platform.get_processor().get_account();
    let processor_merchant_id = processor_merchant_account.get_id();
    let db = &*state.store;
    let key_manager_state = (&state).into();
    let authentication = db
        .find_authentication_by_processor_merchant_id_authentication_id(
            processor_merchant_id,
            &authentication_id,
            platform.get_processor().get_key_store(),
            &key_manager_state,
            processor_merchant_account.storage_scheme,
        )
        .await
        .to_not_found_response(ApiErrorResponse::AuthenticationNotFound {
            id: authentication_id.get_string_repr().to_owned(),
        })?;

    req.client_secret
        .map(|client_secret| {
            utils::authenticate_authentication_client_secret_and_check_expiry(
                client_secret.peek(),
                &authentication,
            )
        })
        .transpose()?;

    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_organization_id(processor_merchant_account.organization_id.clone());

    let profile_id = authentication.profile_id.clone();

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(platform.get_processor().get_key_store(), &profile_id)
        .await
        .to_not_found_response(ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    let browser_info = authentication
        .browser_info
        .clone()
        .map(|browser_info| browser_info.parse_value::<BrowserInformation>("BrowserInformation"))
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to parse browser information from authentication table")?;

    let (authentication_connector, three_ds_connector_account) =
        auth_utils::get_authentication_connector_data(
            &state,
            platform.get_processor(),
            &business_profile,
            authentication.authentication_connector.clone(),
        )
        .await?;

    let authentication_details = business_profile
        .authentication_connector_details
        .clone()
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("authentication_connector_details not configured by the merchant")?;

    let webhook_url = three_ds_connector_account
        .get_webhook_url(&state.base_url)
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable(
            "Failed to construct the connector webhook URL: merchant connector account is a cached value without a merchant_connector_id",
        )?;

    let routing_region = utils::fetch_routing_region_for_uas(&state, &dimensions).await;

    let customer_details = get_customer_data_from_authentication(
        &key_manager_state,
        platform.get_processor().get_key_store(),
        &authentication,
    )
    .await?;

    let auth_response = <ExternalAuthentication as UnifiedAuthenticationService>::authentication(
        &state,
        &business_profile,
        &common_enums::PaymentMethod::Card,
        browser_info,
        authentication.amount,
        authentication.currency,
        MessageCategory::Payment,
        req.device_channel,
        authentication.clone(),
        None,
        req.sdk_information.clone(),
        req.threeds_method_comp_ind,
        authentication
            .email
            .clone()
            .map(common_utils::pii::Email::from),
        webhook_url,
        &three_ds_connector_account,
        &authentication_connector.to_string(),
        None,
        authentication.force_3ds_challenge,
        authentication.psd2_sca_exemption_type,
        Some(routing_region),
        customer_details,
    )
    .await?;

    let authentication = Box::pin(utils::external_authentication_update_trackers(
        &state,
        auth_response,
        authentication.clone(),
        None,
        platform.get_processor().get_key_store(),
        None,
        None,
        None,
        None,
        req.sdk_information
            .and_then(|sdk_information| sdk_information.device_details),
        None,
        None,
        processor_merchant_account.storage_scheme,
    ))
    .await?;

    let (authentication_value, eci) = match auth_flow {
        AuthFlow::Client => (None, None),
        AuthFlow::Merchant => {
            if let Some(common_enums::TransactionStatus::Success) = authentication.trans_status {
                let tokenised_data = payment_methods::vault::get_tokenized_data(
                    &state,
                    authentication_id.get_string_repr(),
                    false,
                    platform.get_processor().get_key_store().key.get_inner(),
                )
                .await
                .inspect_err(|err| router_env::logger::error!(tokenized_data_result=?err))
                .attach_printable("cavv not present after authentication status is success")?;
                (
                    Some(Secret::new(tokenised_data.value1)),
                    authentication.eci.clone(),
                )
            } else {
                (None, None)
            }
        }
    };

    let response = AuthenticationAuthenticateResponse::foreign_try_from((
        &authentication,
        authentication_value,
        eci,
        authentication_details,
    ))?;

    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        response,
    ))
}

// Trait for Eligibility Checks
#[cfg(feature = "v1")]
#[async_trait::async_trait]
trait EligibilityCheck {
    type Output;

    // Determine if the check should be run based on the runtime checks
    async fn should_run(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        authentication_id: &common_utils::id_type::AuthenticationId,
    ) -> CustomResult<bool, ApiErrorResponse>;

    // Run the actual check and return the SDK Next Action if applicable
    async fn execute_check(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        authentication_eligibility_check_request: &AuthenticationEligibilityCheckRequest,
    ) -> CustomResult<Self::Output, ApiErrorResponse>;

    fn transform(output: Self::Output) -> Option<AuthenticationSdkNextAction>;
}

// Result of an Eligibility Check
#[cfg(feature = "v1")]
#[derive(Debug, Clone)]
pub enum CheckResult {
    Allow,
    Deny { message: String },
    Await,
}

#[cfg(feature = "v1")]
impl From<CheckResult> for Option<AuthenticationSdkNextAction> {
    fn from(result: CheckResult) -> Self {
        match result {
            CheckResult::Allow => None,
            CheckResult::Deny { message } => Some(AuthenticationSdkNextAction::Deny { message }),
            CheckResult::Await => Some(AuthenticationSdkNextAction::AwaitMerchantCallback),
        }
    }
}

// Perform StoreEligibilityCheckData for the authentication
#[cfg(feature = "v1")]
struct StoreEligibilityCheckData;

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl EligibilityCheck for StoreEligibilityCheckData {
    type Output = CheckResult;

    async fn should_run(
        &self,
        state: &SessionState,
        _platform: &domain::Platform,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        authentication_id: &common_utils::id_type::AuthenticationId,
    ) -> CustomResult<bool, ApiErrorResponse> {
        Ok(dimensions
            .get_should_store_eligibility_check_data_for_authentication(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                Some(authentication_id),
            )
            .await)
    }

    async fn execute_check(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        authentication_eligibility_check_request: &AuthenticationEligibilityCheckRequest,
    ) -> CustomResult<CheckResult, ApiErrorResponse> {
        let redis = &state
            .store
            .get_redis_conn()
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get redis connection")?;
        let key = format!(
            "{}_{}_{}",
            consts::AUTHENTICATION_ELIGIBILITY_CHECK_DATA_KEY,
            platform
                .get_processor()
                .get_account()
                .get_id()
                .get_string_repr(),
            authentication_eligibility_check_request
                .authentication_id
                .get_string_repr()
        );
        redis
            .serialize_and_set_key_with_expiry(
                &key.as_str().into(),
                &authentication_eligibility_check_request.eligibility_check_data,
                consts::AUTHENTICATION_ELIGIBILITY_CHECK_DATA_TTL,
            )
            .await
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to set key in redis")?;
        Ok(CheckResult::Await)
    }

    fn transform(output: CheckResult) -> Option<AuthenticationSdkNextAction> {
        output.into()
    }
}

// Eligibility handler to run all the eligibility checks
#[cfg(feature = "v1")]
pub struct EligibilityHandler {
    state: SessionState,
    platform: domain::Platform,
    authentication_eligibility_check_request: AuthenticationEligibilityCheckRequest,
    dimensions: dimension_state::DimensionsWithProcessorAndProviderMerchantId,
}

#[cfg(feature = "v1")]
impl EligibilityHandler {
    fn new(
        state: SessionState,
        platform: domain::Platform,
        authentication_eligibility_check_request: AuthenticationEligibilityCheckRequest,
        dimensions: dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> Self {
        Self {
            state,
            platform,
            authentication_eligibility_check_request,
            dimensions,
        }
    }

    async fn run_check<C: EligibilityCheck>(
        &self,
        check: C,
    ) -> CustomResult<Option<AuthenticationSdkNextAction>, ApiErrorResponse> {
        let should_run = check
            .should_run(
                &self.state,
                &self.platform,
                &self.dimensions,
                &self
                    .authentication_eligibility_check_request
                    .authentication_id,
            )
            .await?;
        Ok(match should_run {
            true => check
                .execute_check(
                    &self.state,
                    &self.platform,
                    &self.authentication_eligibility_check_request,
                )
                .await
                .map(C::transform)?,
            false => None,
        })
    }
}

#[cfg(feature = "v1")]
pub async fn authentication_eligibility_check_core(
    state: SessionState,
    platform: domain::Platform,
    req: AuthenticationEligibilityCheckRequest,
    _auth_flow: AuthFlow,
) -> RouterResponse<AuthenticationEligibilityCheckResponse> {
    let authentication_id = req.authentication_id.clone();
    let db = &*state.store;
    let processor_merchant_account = platform.get_processor().get_account();
    let processor_merchant_id = processor_merchant_account.get_id();
    let key_manager_state = (&state).into();
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let authentication = db
        .find_authentication_by_processor_merchant_id_authentication_id(
            processor_merchant_id,
            &authentication_id,
            platform.get_processor().get_key_store(),
            &key_manager_state,
            processor_merchant_account.storage_scheme,
        )
        .await
        .to_not_found_response(ApiErrorResponse::AuthenticationNotFound {
            id: authentication_id.get_string_repr().to_owned(),
        })?;

    req.client_secret
        .as_ref()
        .map(|client_secret| {
            utils::authenticate_authentication_client_secret_and_check_expiry(
                client_secret.peek(),
                &authentication,
            )
        })
        .transpose()?;
    let eligibility_handler = EligibilityHandler::new(state, platform, req, dimensions);
    // Run the checks in sequence, short-circuiting on the first that returns a next action
    let sdk_next_action = eligibility_handler
        .run_check(StoreEligibilityCheckData)
        .await?
        .unwrap_or(AuthenticationSdkNextAction::Proceed);
    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        AuthenticationEligibilityCheckResponse {
            authentication_id,
            sdk_next_action,
        },
    ))
}

#[cfg(feature = "v1")]
pub async fn authentication_retrieve_eligibility_check_core(
    state: SessionState,
    platform: domain::Platform,
    req: AuthenticationRetrieveEligibilityCheckRequest,
) -> RouterResponse<AuthenticationRetrieveEligibilityCheckResponse> {
    let redis = &state
        .store
        .get_redis_conn()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?;
    let key = format!(
        "{}_{}_{}",
        consts::AUTHENTICATION_ELIGIBILITY_CHECK_DATA_KEY,
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
        req.authentication_id.get_string_repr()
    );
    let eligibility_check_data: AuthenticationEligibilityCheckData = redis
        .get_key::<String>(&key.as_str().into())
        .await
        .change_context(ApiErrorResponse::GenericNotFoundError {
            message: format!(
                "Eligibility check data not found for authentication id: {}",
                req.authentication_id.get_string_repr()
            ),
        })
        .attach_printable("Failed to get key from redis")?
        .parse_struct("PaymentTokenData")
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("failed to deserialize eligibility check data")?;
    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        AuthenticationRetrieveEligibilityCheckResponse {
            authentication_id: req.authentication_id,
            eligibility_check_data:
                AuthenticationEligibilityCheckResponseData::ClickToPayEnrollmentStatus(
                    ClickToPayEligibilityCheckResponseData {
                        visa: eligibility_check_data
                            .get_click_to_pay_data()
                            .and_then(|data| data.visa.clone().map(|visa| visa.consumer_present)),
                        mastercard: eligibility_check_data.get_click_to_pay_data().and_then(
                            |data| {
                                data.mastercard
                                    .clone()
                                    .map(|mastercard| mastercard.consumer_present)
                            },
                        ),
                    },
                ),
        },
    ))
}

impl
    ForeignTryFrom<(
        &hyperswitch_domain_models::authentication::Authentication,
        Option<Secret<String>>,
        Option<String>,
        diesel_models::business_profile::AuthenticationConnectorDetails,
    )> for AuthenticationAuthenticateResponse
{
    type Error = error_stack::Report<ApiErrorResponse>;

    fn foreign_try_from(
        (authentication, authentication_value, eci, authentication_details): (
            &hyperswitch_domain_models::authentication::Authentication,
            Option<Secret<String>>,
            Option<String>,
            diesel_models::business_profile::AuthenticationConnectorDetails,
        ),
    ) -> Result<Self, Self::Error> {
        let authentication_connector = authentication
            .authentication_connector
            .as_ref()
            .map(|connector| common_enums::AuthenticationConnectors::from_str(connector))
            .transpose()
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Incorrect authentication connector stored in table")?;
        let acs_url = authentication
            .acs_url
            .clone()
            .map(|acs_url| url::Url::parse(&acs_url))
            .transpose()
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to parse the url with param")?;
        let acquirer_details = AcquirerDetails {
            acquirer_bin: authentication.acquirer_bin.clone(),
            acquirer_merchant_id: authentication.acquirer_merchant_id.clone(),
            merchant_country_code: authentication.acquirer_country_code.clone(),
        };
        Ok(Self {
            transaction_status: authentication.trans_status.clone(),
            acs_url,
            challenge_request: authentication.challenge_request.clone(),
            acs_reference_number: authentication.acs_reference_number.clone(),
            acs_trans_id: authentication.acs_trans_id.clone(),
            three_ds_server_transaction_id: authentication.threeds_server_transaction_id.clone(),
            acs_signed_content: authentication.acs_signed_content.clone(),
            three_ds_requestor_url: authentication_details.three_ds_requestor_url.clone(),
            three_ds_requestor_app_url: authentication_details.three_ds_requestor_app_url.clone(),
            error_code: None,
            error_message: authentication.error_message.clone(),
            authentication_value,
            status: authentication.authentication_status,
            authentication_connector,
            eci,
            authentication_id: authentication.authentication_id.clone(),
            acquirer_details: Some(acquirer_details),
        })
    }
}

/// Determines the appropriate authentication sync strategy based on current state
#[cfg(feature = "v1")]
fn determine_auth_sync_strategy(
    authentication: &hyperswitch_domain_models::authentication::Authentication,
    should_disable_vault_tokenization: bool,
    auth_flow: AuthFlow,
) -> AuthSyncStrategy {
    if !authentication.authentication_status.is_terminal_status() {
        AuthSyncStrategy::ExecutePostAuth
    } else if authentication.authentication_status.is_success()
        && should_disable_vault_tokenization
        && auth_flow == AuthFlow::Merchant
    {
        AuthSyncStrategy::UseStoredAuthValue
    } else {
        AuthSyncStrategy::NoOperation
    }
}

/// Executes the full post-authentication flow including connector call, tokenization, and tracker updates
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
async fn execute_post_authentication_flow(
    state: &SessionState,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    authentication: &hyperswitch_domain_models::authentication::Authentication,
    authentication_connector: &common_enums::AuthenticationConnectors,
    three_ds_connector_account: &MerchantConnectorAccountType,
    authentication_id: &common_utils::id_type::AuthenticationId,
    merchant_id: &common_utils::id_type::MerchantId,
    merchant_account: &domain::MerchantAccount,
    should_disable_vault_tokenization: bool,
) -> RouterResult<(
    hyperswitch_domain_models::authentication::Authentication,
    Option<api_models::authentication::AuthenticationPaymentMethodDataResponse>,
    Option<api_models::authentication::AuthenticationVaultTokenData>,
    Option<api_models::authentication::AuthenticationDetails>,
)> {
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_organization_id(merchant_account.organization_id.clone());
    let post_auth_response = if authentication_connector.is_click_to_pay() {
        let response = ClickToPay::post_authentication(
            state,
            business_profile,
            None,
            &three_ds_connector_account.clone(),
            &authentication_connector.to_string(),
            authentication_id,
            common_enums::PaymentMethod::Card,
            merchant_id,
            None,
            None,
        )
        .await?;
        metrics::POST_AUTHENTICATION_CARDS_SUCCESSFULLY_DECRYPTED.add(1, &[]);
        response
    } else {
        let routing_region = utils::fetch_routing_region_for_uas(state, &dimensions).await;
        ExternalAuthentication::post_authentication(
            state,
            business_profile,
            None,
            three_ds_connector_account,
            &authentication_connector.to_string(),
            authentication_id,
            common_enums::PaymentMethod::Card,
            merchant_id,
            Some(authentication),
            Some(routing_region),
        )
        .await?
    };

    let (vault_token_data, authentication_details) = if should_disable_vault_tokenization {
        // Do not tokenize if the disable flag is present in the config
        let authentication_details =
            if let Ok(UasAuthenticationResponseData::PostAuthentication {
                authentication_details,
            }) = post_auth_response.response.clone()
            {
                let authentication_cryptogram = authentication_details
                    .dynamic_data_details
                    .as_ref()
                    .and_then(|data| {
                        data.dynamic_data_value.clone().map(|dynamic_data_value| {
                            api_models::authentication::Cryptogram::Cavv {
                                authentication_cryptogram: dynamic_data_value,
                            }
                        })
                    });
                let authentication_details = api_models::authentication::AuthenticationDetails {
                    three_ds_data: Some(api_models::authentication::ExternalThreeDsData {
                        authentication_cryptogram,
                        eci: authentication_details.eci.clone(),
                        ds_trans_id: authentication_details
                            .dynamic_data_details
                            .as_ref()
                            .and_then(|data| data.ds_trans_id.clone()),
                        transaction_status: authentication_details
                            .trans_status
                            .unwrap_or(common_enums::TransactionStatus::Failure),
                        version: authentication.maximum_supported_version.clone(),
                    }),
                };
                Some(authentication_details)
            } else {
                None
            };

        (None, authentication_details)
    } else {
        let response = Box::pin(utils::get_auth_multi_token_from_external_vault(
            state,
            platform,
            business_profile,
            &post_auth_response,
        ))
        .await?;
        metrics::POST_AUTHENTICATION_TOKEN_PUSHED_TO_VGS.add(1, &[]);
        (response, None)
    };

    let payment_method_data = utils::get_authentication_payment_method_data(&post_auth_response);

    let auth_update_response = Box::pin(utils::external_authentication_update_trackers(
        state,
        post_auth_response,
        authentication.clone(),
        None,
        platform.get_processor().get_key_store(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        merchant_account.storage_scheme,
    ))
    .await?;

    Ok((
        auth_update_response,
        payment_method_data,
        vault_token_data,
        authentication_details,
    ))
}

/// Uses the stored authentication value for terminal success cases in merchant flow
#[cfg(feature = "v1")]
async fn use_stored_authentication_value(
    state: &SessionState,
    platform: &domain::Platform,
    authentication: &hyperswitch_domain_models::authentication::Authentication,
    authentication_id: &common_utils::id_type::AuthenticationId,
    should_disable_vault_tokenization: bool,
) -> RouterResult<(
    hyperswitch_domain_models::authentication::Authentication,
    Option<api_models::authentication::AuthenticationPaymentMethodDataResponse>,
    Option<api_models::authentication::AuthenticationVaultTokenData>,
    Option<api_models::authentication::AuthenticationDetails>,
)> {
    if should_disable_vault_tokenization {
        let authentication_value = payment_methods::vault::get_tokenized_data(
            state,
            authentication_id.get_string_repr(),
            false,
            platform.get_processor().get_key_store().key.get_inner(),
        )
        .await
        .inspect_err(|err| router_env::logger::error!(tokenized_data_result=?err))
        .attach_printable("cavv not present after authentication flow")
        .ok();

        let post_authentication_details = authentication
            .get_post_authentication_details(authentication_value.map(|value| value.value1));

        let authentication_cryptogram = post_authentication_details
            .dynamic_data_details
            .as_ref()
            .and_then(|data| {
                data.dynamic_data_value.clone().map(|dynamic_data_value| {
                    api_models::authentication::Cryptogram::Cavv {
                        authentication_cryptogram: dynamic_data_value,
                    }
                })
            });

        let authentication_details = api_models::authentication::AuthenticationDetails {
            three_ds_data: Some(api_models::authentication::ExternalThreeDsData {
                authentication_cryptogram,
                eci: post_authentication_details.eci,
                ds_trans_id: post_authentication_details
                    .dynamic_data_details
                    .as_ref()
                    .and_then(|data| data.ds_trans_id.clone()),
                transaction_status: post_authentication_details
                    .trans_status
                    .unwrap_or(common_enums::TransactionStatus::Failure),
                version: authentication.maximum_supported_version.clone(),
            }),
        };

        Ok((
            authentication.clone(),
            None,
            None,
            Some(authentication_details),
        ))
    } else {
        Ok((authentication.clone(), None, None, None))
    }
}

#[cfg(feature = "v1")]
pub async fn authentication_sync_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<common_utils::id_type::ProfileId>,
    auth_flow: AuthFlow,
    req: AuthenticationSyncRequest,
) -> RouterResponse<AuthenticationSyncResponse> {
    let authentication_id = req.authentication_id;
    let processor_merchant_account = platform.get_processor().get_account();
    let processor_merchant_id = processor_merchant_account.get_id();
    let db = &*state.store;
    let key_manager_state = (&state).into();
    let authentication = db
        .find_authentication_by_processor_merchant_id_authentication_id(
            processor_merchant_id,
            &authentication_id,
            platform.get_processor().get_key_store(),
            &key_manager_state,
            processor_merchant_account.storage_scheme,
        )
        .await
        .to_not_found_response(ApiErrorResponse::AuthenticationNotFound {
            id: authentication_id.get_string_repr().to_owned(),
        })?;

    core_utils::validate_profile_id_from_auth_layer(profile_id_from_auth_layer, &authentication)?;

    req.client_secret
        .map(|client_secret| {
            utils::authenticate_authentication_client_secret_and_check_expiry(
                client_secret.peek(),
                &authentication,
            )
        })
        .transpose()?;

    let profile_id = authentication.profile_id.clone();

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(platform.get_processor().get_key_store(), &profile_id)
        .await
        .to_not_found_response(ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_organization_id(
            platform
                .get_processor()
                .get_account()
                .organization_id
                .clone(),
        )
        .with_profile_id(profile_id.clone());

    let (authentication_connector, three_ds_connector_account) =
        auth_utils::get_authentication_connector_data(
            &state,
            platform.get_processor(),
            &business_profile,
            authentication.authentication_connector.clone(),
        )
        .await?;

    if authentication_connector.is_pre_auth_required_in_post_authn_flow() {
        let service_details = req.payment_method_details.and_then(|details| {
            details
                .payment_method_data
                .get_click_to_pay_details()
                .cloned()
        });

        let domain_service_details = hyperswitch_domain_models::router_request_types::unified_authentication_service::CtpServiceDetails {
            service_session_ids: Some(ServiceSessionIds {
                merchant_transaction_id: service_details
                    .as_ref()
                    .and_then(|details| details.merchant_transaction_id.clone()),
                correlation_id: service_details
                    .as_ref()
                    .and_then(|details| details.correlation_id.clone()),
                x_src_flow_id: service_details
                    .as_ref()
                    .and_then(|details| details.x_src_flow_id.clone()),
            }),
            payment_details: None,
        };

        let transaction_details = TransactionDetails {
            amount: authentication.amount,
            currency: authentication.currency,
            device_channel: None,
            message_category: None,
            force_3ds_challenge: authentication.force_3ds_challenge,
            psd2_sca_exemption_type: authentication.psd2_sca_exemption_type,
        };
        let routing_region =
            utils::fetch_routing_region_for_uas(&state, &dimensions.without_profile_id()).await;

        let authentication_info = Some(AuthenticationInfo {
            authentication_type: None,
            authentication_reasons: None,
            consent_received: false, // This is not relevant in this flow so keeping it as false
            is_authenticated: false, // This is not relevant in this flow so keeping it as false
            locale: None,
            supported_card_brands: None,
            encrypted_payload: service_details
                .as_ref()
                .and_then(|details| details.encrypted_payload.clone()),
        });
        let pre_authentication_request_data = UasPreAuthenticationRequestData {
            service_details: Some(domain_service_details),
            transaction_details: Some(transaction_details),
            payment_details: None,
            authentication_info,
            merchant_details: None,
            billing_address: None,
            acquirer_bin: None,
            acquirer_merchant_id: None,
            routing_region: Some(routing_region),
            customer_details: None,
        };
        // call pre-auth
        let pre_auth_router_data: UasPreAuthenticationRouterData =
            utils::construct_uas_router_data(
                &state,
                authentication_connector.to_string(),
                common_enums::PaymentMethod::Card,
                authentication.merchant_id.clone(),
                None,
                pre_authentication_request_data,
                &three_ds_connector_account,
                Some(authentication.authentication_id.to_owned()),
                None,
            )?;

        let _pre_auth_response = Box::pin(utils::do_auth_connector_call(
            &state,
            UNIFIED_AUTHENTICATION_SERVICE.to_string(),
            pre_auth_router_data,
        ))
        .await?;
    }

    // Determine whether to tokenise or not

    let should_disable_vault_tokenization = dimensions
        .without_profile_id()
        .get_should_disable_vault_tokenization(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;

    // Determine the authentication sync strategy based on current state
    let strategy = determine_auth_sync_strategy(
        &authentication,
        should_disable_vault_tokenization,
        auth_flow,
    );

    // Execute the appropriate flow based on the strategy
    let (updated_authentication, payment_method_data, vault_token_data, authentication_details) =
        match strategy {
            AuthSyncStrategy::ExecutePostAuth => {
                Box::pin(execute_post_authentication_flow(
                    &state,
                    &platform,
                    &business_profile,
                    &authentication,
                    &authentication_connector,
                    &three_ds_connector_account,
                    &authentication_id,
                    processor_merchant_id,
                    processor_merchant_account,
                    should_disable_vault_tokenization,
                ))
                .await?
            }
            AuthSyncStrategy::UseStoredAuthValue => {
                use_stored_authentication_value(
                    &state,
                    &platform,
                    &authentication,
                    &authentication_id,
                    should_disable_vault_tokenization,
                )
                .await?
            }
            AuthSyncStrategy::NoOperation => (authentication, None, None, None),
        };

    let eci = match auth_flow {
        AuthFlow::Client => None,
        AuthFlow::Merchant => {
            if let Some(common_enums::TransactionStatus::Success) =
                updated_authentication.trans_status
            {
                updated_authentication.eci.clone()
            } else {
                None
            }
        }
    };

    let acquirer_details = Some(AcquirerDetails {
        acquirer_bin: updated_authentication.acquirer_bin.clone(),
        acquirer_merchant_id: updated_authentication.acquirer_merchant_id.clone(),
        merchant_country_code: updated_authentication.acquirer_country_code.clone(),
    });

    let browser_info = updated_authentication
        .browser_info
        .clone()
        .map(|browser_info| {
            browser_info.parse_value::<payments::BrowserInformation>("BrowserInformation")
        })
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)?;

    let amount = updated_authentication
        .amount
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("amount failed to get amount from authentication table")?;
    let currency = updated_authentication
        .currency
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("currency failed to get currency from authentication table")?;

    let authentication_connector = updated_authentication
        .authentication_connector
        .map(|connector| common_enums::AuthenticationConnectors::from_str(&connector))
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Incorrect authentication connector stored in table")?;

    let billing = updated_authentication
        .billing_address
        .map(|billing| {
            billing
                .into_inner()
                .expose()
                .parse_value::<payments::Address>("Address")
        })
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to parse billing address")?;

    let shipping = updated_authentication
        .shipping_address
        .map(|shipping| {
            shipping
                .into_inner()
                .expose()
                .parse_value::<payments::Address>("Address")
        })
        .transpose()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to parse shipping address")?;

    let response = AuthenticationSyncResponse {
        authentication_id: authentication_id.clone(),
        merchant_id: processor_merchant_id.clone(),
        status: updated_authentication.authentication_status,
        client_secret: updated_authentication
            .authentication_client_secret
            .map(Secret::new),
        amount,
        currency,
        authentication_connector,
        force_3ds_challenge: updated_authentication.force_3ds_challenge,
        return_url: updated_authentication.return_url.clone(),
        created_at: updated_authentication.created_at,
        profile_id: updated_authentication.profile_id.clone(),
        psd2_sca_exemption_type: updated_authentication.psd2_sca_exemption_type,
        acquirer_details,
        error_message: updated_authentication.error_message.clone(),
        error_code: updated_authentication.error_code.clone(),
        threeds_server_transaction_id: updated_authentication.threeds_server_transaction_id.clone(),
        maximum_supported_3ds_version: updated_authentication.maximum_supported_version.clone(),
        connector_authentication_id: updated_authentication.connector_authentication_id.clone(),
        three_ds_method_data: updated_authentication.three_ds_method_data.clone(),
        three_ds_method_url: updated_authentication.three_ds_method_url.clone(),
        message_version: updated_authentication.message_version.clone(),
        connector_metadata: updated_authentication.connector_metadata.clone(),
        directory_server_id: updated_authentication.directory_server_id.clone(),
        payment_method_data,
        vault_token_data,
        billing,
        shipping,
        browser_information: browser_info,
        email: updated_authentication.email,
        transaction_status: updated_authentication.trans_status.clone(),
        acs_url: updated_authentication.acs_url.clone(),
        challenge_request: updated_authentication.challenge_request.clone(),
        acs_reference_number: updated_authentication.acs_reference_number.clone(),
        acs_trans_id: updated_authentication.acs_trans_id.clone(),
        acs_signed_content: updated_authentication.acs_signed_content,
        three_ds_requestor_url: business_profile
            .authentication_connector_details
            .clone()
            .map(|details| details.three_ds_requestor_url),
        three_ds_requestor_app_url: business_profile
            .authentication_connector_details
            .and_then(|details| details.three_ds_requestor_app_url),
        profile_acquirer_id: updated_authentication.profile_acquirer_id.clone(),
        eci,
        authentication_details,
    };
    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        response,
    ))
}

#[cfg(feature = "v1")]
pub async fn authentication_post_sync_core(
    state: SessionState,
    platform: domain::Platform,
    req: AuthenticationSyncPostUpdateRequest,
) -> RouterResponse<()> {
    let authentication_id = req.authentication_id;
    let processor_merchant_account = platform.get_processor().get_account();
    let processor_merchant_id = processor_merchant_account.get_id();
    let db = &*state.store;
    let key_manager_state = (&state).into();
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_organization_id(processor_merchant_account.organization_id.clone());
    let authentication = db
        .find_authentication_by_processor_merchant_id_authentication_id(
            processor_merchant_id,
            &authentication_id,
            platform.get_processor().get_key_store(),
            &key_manager_state,
            processor_merchant_account.storage_scheme,
        )
        .await
        .to_not_found_response(ApiErrorResponse::AuthenticationNotFound {
            id: authentication_id.get_string_repr().to_owned(),
        })?;

    ensure_not_terminal_status(authentication.trans_status.clone())?;

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(
            platform.get_processor().get_key_store(),
            &authentication.profile_id,
        )
        .await
        .to_not_found_response(ApiErrorResponse::ProfileNotFound {
            id: authentication.profile_id.get_string_repr().to_owned(),
        })?;

    let (authentication_connector, three_ds_connector_account) =
        auth_utils::get_authentication_connector_data(
            &state,
            platform.get_processor(),
            &business_profile,
            authentication.authentication_connector.clone(),
        )
        .await?;
    let routing_region = utils::fetch_routing_region_for_uas(&state, &dimensions).await;

    let post_auth_response =
        <ExternalAuthentication as UnifiedAuthenticationService>::post_authentication(
            &state,
            &business_profile,
            None,
            &three_ds_connector_account,
            &authentication_connector.to_string(),
            &authentication_id,
            common_enums::PaymentMethod::Card,
            processor_merchant_id,
            Some(&authentication),
            Some(routing_region),
        )
        .await?;

    let updated_authentication = Box::pin(utils::external_authentication_update_trackers(
        &state,
        post_auth_response,
        authentication.clone(),
        None,
        platform.get_processor().get_key_store(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        processor_merchant_account.storage_scheme,
    ))
    .await?;

    let authentication_details = business_profile
        .authentication_connector_details
        .clone()
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("authentication_connector_details not configured by the merchant")?;

    let authentication_response = AuthenticationAuthenticateResponse::foreign_try_from((
        &updated_authentication,
        None,
        None,
        authentication_details,
    ))?;

    let hash_key =
        EffectiveHashKey::for_profile(&business_profile, platform.get_processor().get_account());

    let redirect_response = helpers::get_handle_response_url_for_modular_authentication(
        authentication_id,
        &business_profile,
        &hash_key,
        &authentication_response,
        authentication_connector.to_string(),
        authentication.return_url,
        updated_authentication
            .authentication_client_secret
            .clone()
            .map(Secret::new)
            .as_ref(),
        updated_authentication.amount,
    )?;

    Ok(hyperswitch_domain_models::api::ApplicationResponse::JsonForRedirection(redirect_response))
}

fn ensure_not_terminal_status(
    status: Option<common_enums::TransactionStatus>,
) -> Result<(), error_stack::Report<ApiErrorResponse>> {
    status
        .filter(|s| s.clone().is_terminal_state())
        .map(|s| {
            Err(error_stack::Report::new(
                ApiErrorResponse::UnprocessableEntity {
                    message: format!(
                        "authentication status for the given authentication_id is already in {s}"
                    ),
                },
            ))
        })
        .unwrap_or(Ok(()))
}

#[cfg(feature = "v1")]
pub async fn authentication_session_core(
    state: SessionState,
    platform: domain::Platform,
    req: AuthenticationSessionTokenRequest,
) -> RouterResponse<api_models::authentication::AuthenticationSessionResponse> {
    let processor_merchant_account = platform.get_processor().get_account();
    let processor_merchant_id = processor_merchant_account.get_id();
    let key_manager_state = (&state).into();

    let authentication_id = req.authentication_id;
    let authentication = state
        .store
        .find_authentication_by_processor_merchant_id_authentication_id(
            processor_merchant_id,
            &authentication_id,
            platform.get_processor().get_key_store(),
            &key_manager_state,
            processor_merchant_account.storage_scheme,
        )
        .await
        .to_not_found_response(ApiErrorResponse::AuthenticationNotFound {
            id: authentication_id.get_string_repr().to_owned(),
        })?;

    req.client_secret
        .map(|client_secret| {
            utils::authenticate_authentication_client_secret_and_check_expiry(
                client_secret.peek(),
                &authentication,
            )
        })
        .transpose()?;

    let mut session_tokens = Vec::new();

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(
            platform.get_processor().get_key_store(),
            &authentication.profile_id,
        )
        .await
        .to_not_found_response(ApiErrorResponse::ProfileNotFound {
            id: authentication.profile_id.get_string_repr().to_owned(),
        })?;

    if business_profile.is_click_to_pay_enabled {
        if let Some(value) = business_profile.authentication_product_ids.clone() {
            let session_token = get_session_token_for_click_to_pay(
                &state,
                platform.get_processor(),
                value,
                &authentication,
            )
            .await?;
            session_tokens.push(session_token);
        }
    }

    let response = api_models::authentication::AuthenticationSessionResponse {
        authentication_id,
        session_token: session_tokens,
    };

    Ok(hyperswitch_domain_models::api::ApplicationResponse::Json(
        response,
    ))
}

#[cfg(feature = "v1")]
pub async fn get_session_token_for_click_to_pay(
    state: &SessionState,
    processor: &domain::Processor,
    authentication_product_ids: common_types::payments::AuthenticationConnectorAccountMap,
    authentication: &hyperswitch_domain_models::authentication::Authentication,
) -> RouterResult<api_models::authentication::AuthenticationSessionToken> {
    let click_to_pay_mca_id = authentication_product_ids
        .get_click_to_pay_connector_account_id()
        .change_context(ApiErrorResponse::MissingRequiredField {
            field_name: "authentication_product_ids".into(),
        })?;
    let key_manager_state = &state.into();

    let merchant_connector_account = state
        .accounts_store
        .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
            processor.get_account().get_id(),
            &click_to_pay_mca_id,
            processor.get_key_store(),
        )
        .await
        .to_not_found_response(ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: click_to_pay_mca_id.get_string_repr().to_string(),
        })?;

    let click_to_pay_metadata: hyperswitch_domain_models::payments::ClickToPayMetaData =
        merchant_connector_account
            .metadata
            .clone()
            .parse_value("ClickToPayMetaData")
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Error while parsing ClickToPayMetaData")?;
    let transaction_currency = authentication
        .currency
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("currency is not present in payment_data.payment_intent")?;
    let required_amount_type = common_utils::types::StringMajorUnitForConnector;
    let amount = authentication
        .amount
        .ok_or(ApiErrorResponse::InternalServerError)
        .attach_printable("amount is not present in authentication")?;
    let transaction_amount = required_amount_type
        .convert(amount, transaction_currency)
        .change_context(ApiErrorResponse::AmountConversionFailed {
            amount_type: "string major unit",
        })?;

    let customer_details_decrypted = authentication
        .customer_details
        .clone()
        .async_lift(|inner| async {
            domain::types::crypto_operation::<serde_json::Value, hyperswitch_masking::WithType>(
                key_manager_state,
                common_utils::type_name!(Authentication),
                domain::types::CryptoOperation::DecryptOptional(inner),
                common_utils::types::keymanager::Identifier::Merchant(
                    processor.get_key_store().merchant_id.clone(),
                ),
                processor.get_key_store().key.peek(),
            )
            .await
            .and_then(|val| val.try_into_optionaloperation())
        })
        .await
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to decrypt email from authentication table")?;

    let customer_details = customer_details_decrypted
        .parse_value("CustomerData")
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Error while parsing customer data from authentication table")?;

    validate_customer_details_for_click_to_pay(&customer_details)?;

    let provider = merchant_connector_account
        .get_ctp_service_provider()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable(
            "Error while parsing ctp service provider from merchant connector account",
        )?;

    let card_brands = [
        common_enums::CardNetwork::Mastercard,
        common_enums::CardNetwork::Visa,
    ]
    .iter()
    .cloned()
    .collect::<std::collections::HashSet<_>>();

    Ok(
        api_models::authentication::AuthenticationSessionToken::ClickToPay(Box::new(
            payments::ClickToPaySessionResponse {
                dpa_id: click_to_pay_metadata.dpa_id,
                dpa_name: click_to_pay_metadata.dpa_name,
                locale: click_to_pay_metadata.locale,
                card_brands,
                acquirer_bin: click_to_pay_metadata.acquirer_bin,
                acquirer_merchant_id: click_to_pay_metadata.acquirer_merchant_id,
                merchant_category_code: click_to_pay_metadata.merchant_category_code,
                merchant_country_code: click_to_pay_metadata.merchant_country_code,
                transaction_amount,
                transaction_currency_code: transaction_currency,
                phone_number: customer_details.phone.clone(),
                email: customer_details.email.clone(),
                phone_country_code: customer_details.phone_country_code.clone(),
                provider,
                dpa_client_id: click_to_pay_metadata.dpa_client_id.clone(),
            },
        )),
    )
}
