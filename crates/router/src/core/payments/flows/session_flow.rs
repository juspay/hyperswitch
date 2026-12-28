use api_models::{
    admin as admin_types,
    payments::{self as payment_types, PaypalCaptureMethod},
};
use async_trait::async_trait;
use common_utils::{
    ext_traits::ByteSliceExt,
    fp_utils,
    request::RequestContent,
    types::{AmountConvertor, StringMajorUnitForConnector},
};
use error_stack::{Report, ResultExt};
#[cfg(feature = "v2")]
use hyperswitch_domain_models::payments::PaymentIntentData;
use hyperswitch_interfaces::api::ConnectorSpecifications;
use hyperswitch_masking::{ExposeInterface, ExposeOptionInterface};

use super::{ConstructFlowSpecificData, Feature};
use crate::{
    consts::PROTOCOL,
    core::{
        configs::dimension_state,
        errors::{self, ConnectorErrorExt, RouterResult},
        payments::{
            self, access_token, callback_urls::ConnectorCallbackUrls, customers, gateway,
            gateway::context as gateway_context, helpers, transformers, PaymentData,
        },
    },
    headers, logger,
    routes::{self, app::settings, metrics},
    services,
    types::{
        self,
        api::{self, enums},
        domain,
    },
    utils::OptionExt,
};

#[cfg(feature = "v2")]
#[async_trait]
impl
    ConstructFlowSpecificData<api::Session, types::PaymentsSessionData, types::PaymentsResponseData>
    for PaymentIntentData<api::Session>
{
    async fn construct_router_data<'a>(
        &self,
        state: &routes::SessionState,
        connector_id: &str,
        processor: &domain::Processor,
        customer: &Option<domain::Customer>,
        merchant_connector_account: &domain::MerchantConnectorAccountTypeDetails,
        merchant_recipient_data: Option<types::MerchantRecipientData>,
        header_payload: Option<hyperswitch_domain_models::payments::HeaderPayload>,
        _connector_callback_urls: &mut ConnectorCallbackUrls,
    ) -> RouterResult<types::PaymentsSessionRouterData> {
        Box::pin(transformers::construct_payment_router_data_for_sdk_session(
            state,
            self.clone(),
            connector_id,
            processor,
            customer,
            merchant_connector_account,
            merchant_recipient_data,
            header_payload,
        ))
        .await
    }
}

#[cfg(feature = "v1")]
#[async_trait]
impl
    ConstructFlowSpecificData<api::Session, types::PaymentsSessionData, types::PaymentsResponseData>
    for PaymentData<api::Session>
{
    async fn construct_router_data<'a>(
        &self,
        state: &routes::SessionState,
        connector_id: &str,
        processor: &domain::Processor,
        business_profile: &domain::Profile,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
        merchant_recipient_data: Option<types::MerchantRecipientData>,
        header_payload: Option<hyperswitch_domain_models::payments::HeaderPayload>,
        payment_method: Option<common_enums::PaymentMethod>,
        payment_method_type: Option<common_enums::PaymentMethodType>,
        connector_callback_urls: &mut ConnectorCallbackUrls,
    ) -> RouterResult<types::PaymentsSessionRouterData> {
        fp_utils::when(merchant_connector_account.is_disabled(), || {
            Err(errors::ApiErrorResponse::MerchantConnectorAccountDisabled)
        })?;

        Box::pin(transformers::construct_payment_router_data::<
            api::Session,
            types::PaymentsSessionData,
        >(
            state,
            self.clone(),
            connector_id,
            processor,
            business_profile,
            merchant_connector_account,
            merchant_recipient_data,
            header_payload,
            payment_method,
            payment_method_type,
            connector_callback_urls,
        ))
        .await
    }
}

#[async_trait]
impl Feature<api::Session, types::PaymentsSessionData> for types::PaymentsSessionRouterData {
    async fn decide_flows<'a>(
        self,
        state: &routes::SessionState,
        connector: &api::ConnectorData,
        call_connector_action: payments::CallConnectorAction,
        _connector_request: Option<services::Request>,
        business_profile: &domain::Profile,
        header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        _return_raw_connector_response: Option<bool>,
        gateway_context: gateway_context::RouterGatewayContext,
    ) -> RouterResult<Self> {
        metrics::SESSION_TOKEN_CREATED.add(
            1,
            router_env::metric_attributes!(("connector", connector.connector_name.to_string())),
        );
        self.decide_flow(
            state,
            connector,
            Some(true),
            call_connector_action,
            business_profile,
            header_payload,
            gateway_context,
        )
        .await
    }

    async fn add_access_token<'a>(
        &self,
        state: &routes::SessionState,
        connector: &api::ConnectorData,
        _processor: &domain::Processor,
        creds_identifier: Option<&str>,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<types::AddAccessTokenResult> {
        Box::pin(access_token::add_access_token(
            state,
            connector,
            self,
            creds_identifier,
            gateway_context,
            None,
        ))
        .await
    }

    async fn create_connector_customer<'a>(
        &self,
        state: &routes::SessionState,
        connector: &api::ConnectorData,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<Option<String>> {
        customers::create_connector_customer(
            state,
            connector,
            self,
            types::ConnectorCustomerData::try_from(self)?,
            gateway_context,
        )
        .await
    }
}

/// This function checks if for a given connector, payment_method and payment_method_type,
/// the list of required_field_type is present in dynamic fields
#[cfg(feature = "v1")]
fn is_dynamic_fields_required(
    required_fields: &settings::RequiredFields,
    payment_method: enums::PaymentMethod,
    payment_method_type: enums::PaymentMethodType,
    connector: types::Connector,
    required_field_type: Vec<enums::FieldType>,
) -> bool {
    required_fields
        .0
        .get(&payment_method)
        .and_then(|pm_type| pm_type.0.get(&payment_method_type))
        .and_then(|required_fields_for_connector| {
            required_fields_for_connector.fields.get(&connector)
        })
        .map(|required_fields_final| {
            required_fields_final
                .non_mandate
                .iter()
                .any(|(_, val)| required_field_type.contains(&val.field_type))
                || required_fields_final
                    .mandate
                    .iter()
                    .any(|(_, val)| required_field_type.contains(&val.field_type))
                || required_fields_final
                    .common
                    .iter()
                    .any(|(_, val)| required_field_type.contains(&val.field_type))
        })
        .unwrap_or(false)
}

/// This function checks if for a given connector, payment_method and payment_method_type,
/// the list of required_field_type is present in dynamic fields
#[cfg(feature = "v2")]
fn is_dynamic_fields_required(
    required_fields: &settings::RequiredFields,
    payment_method: enums::PaymentMethod,
    payment_method_type: enums::PaymentMethodType,
    connector: types::Connector,
    required_field_type: Vec<enums::FieldType>,
) -> bool {
    required_fields
        .0
        .get(&payment_method)
        .and_then(|pm_type| pm_type.0.get(&payment_method_type))
        .and_then(|required_fields_for_connector| {
            required_fields_for_connector.fields.get(&connector)
        })
        .map(|required_fields_final| {
            required_fields_final
                .non_mandate
                .iter()
                .flatten()
                .any(|field_info| required_field_type.contains(&field_info.field_type))
                || required_fields_final
                    .mandate
                    .iter()
                    .flatten()
                    .any(|field_info| required_field_type.contains(&field_info.field_type))
                || required_fields_final
                    .common
                    .iter()
                    .flatten()
                    .any(|field_info| required_field_type.contains(&field_info.field_type))
        })
        .unwrap_or(false)
}

fn build_apple_pay_session_request(
    state: &routes::SessionState,
    request: payment_types::ApplepaySessionRequest,
    apple_pay_merchant_cert: hyperswitch_masking::Secret<String>,
    apple_pay_merchant_cert_key: hyperswitch_masking::Secret<String>,
) -> RouterResult<services::Request> {
    let mut url = state.conf.connectors.applepay.base_url.to_owned();
    url.push_str("paymentservices/paymentSession");

    let session_request = services::RequestBuilder::new()
        .method(services::Method::Post)
        .url(url.as_str())
        .attach_default_headers()
        .headers(vec![(
            headers::CONTENT_TYPE.to_string(),
            "application/json".to_string().into(),
        )])
        .set_body(RequestContent::Json(Box::new(request)))
        .add_certificate(Some(apple_pay_merchant_cert))
        .add_certificate_key(Some(apple_pay_merchant_cert_key))
        .build();
    Ok(session_request)
}

async fn create_applepay_session_token(
    state: &routes::SessionState,
    router_data: &types::PaymentsSessionRouterData,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
    header_payload: hyperswitch_domain_models::payments::HeaderPayload,
) -> RouterResult<types::PaymentsSessionRouterData> {
    let delayed_response = is_session_response_delayed(state, connector);
    let apple_pay_next_action =
        resolve_wallet_eligibility_next_action(state, router_data, business_profile).await;
    if delayed_response {
        let delayed_response_apple_pay_session =
            Some(payment_types::ApplePaySessionResponse::NoSessionResponse(
                api_models::payments::NullObject,
            ));
        create_apple_pay_session_response(
            router_data,
            delayed_response_apple_pay_session,
            None, // Apple pay payment request will be none for delayed session response
            connector.connector_name.to_string(),
            delayed_response,
            apple_pay_next_action,
            header_payload,
        )
    } else {
        // Get the apple pay metadata
        let apple_pay_metadata =
            helpers::get_applepay_metadata(router_data.connector_meta_data.clone())
                .attach_printable(
                    "Failed to to fetch apple pay certificates during session call",
                )?;

        // Get payment request data , apple pay session request and merchant keys
        let (
            payment_request_data,
            apple_pay_session_request_optional,
            apple_pay_merchant_cert,
            apple_pay_merchant_cert_key,
            apple_pay_merchant_identifier,
            merchant_business_country,
            merchant_configured_domain_optional,
        ) = match apple_pay_metadata {
            payment_types::ApplepaySessionTokenMetadata::ApplePayCombined(
                apple_pay_combined_metadata,
            ) => match apple_pay_combined_metadata.get_combined_metadata_required() {
                Ok(payment_types::ApplePayCombinedMetadata::Simplified {
                    payment_request_data,
                    session_token_data,
                }) => {
                    logger::info!("Apple pay simplified flow");

                    let merchant_identifier = state
                        .conf
                        .applepay_merchant_configs
                        .get_inner()
                        .common_merchant_identifier
                        .clone()
                        .expose();

                    let merchant_business_country = session_token_data.merchant_business_country;

                    let apple_pay_session_request = get_session_request_for_simplified_apple_pay(
                        merchant_identifier.clone(),
                        session_token_data.clone(),
                    );

                    let apple_pay_merchant_cert = state
                        .conf
                        .applepay_decrypt_keys
                        .get_inner()
                        .apple_pay_merchant_cert
                        .clone();

                    let apple_pay_merchant_cert_key = state
                        .conf
                        .applepay_decrypt_keys
                        .get_inner()
                        .apple_pay_merchant_cert_key
                        .clone();

                    (
                        payment_request_data,
                        Ok(apple_pay_session_request),
                        apple_pay_merchant_cert,
                        apple_pay_merchant_cert_key,
                        merchant_identifier,
                        merchant_business_country,
                        Some(session_token_data.initiative_context),
                    )
                }
                Ok(payment_types::ApplePayCombinedMetadata::Manual {
                    payment_request_data,
                    session_token_data,
                }) => {
                    logger::info!("Apple pay manual flow");

                    let apple_pay_session_request = get_session_request_for_manual_apple_pay(
                        session_token_data.clone(),
                        header_payload.x_merchant_domain.clone(),
                    );

                    let merchant_business_country = session_token_data.merchant_business_country;

                    (
                        payment_request_data,
                        apple_pay_session_request,
                        session_token_data.certificate.clone(),
                        session_token_data.certificate_keys,
                        session_token_data.merchant_identifier,
                        merchant_business_country,
                        session_token_data.initiative_context,
                    )
                }
                Err(_) => {
                    if apple_pay_combined_metadata.is_predecrypted_token_supported() {
                        logger::info!("Apple pay only predecrypted flows are enabled");
                        return Ok(types::PaymentsSessionRouterData {
                            response: Ok(types::PaymentsResponseData::SessionResponse {
                                session_token: payment_types::SessionToken::NoSessionTokenReceived,
                            }),
                            ..router_data.clone()
                        });
                    } else {
                        logger::info!("Apple pay No flows are enabled");
                        return Err(errors::ApiErrorResponse::InvalidDataFormat {
                            field_name: "connector_metadata".into(),
                            expected_format: "applepay_metadata_format".to_string(),
                        }
                        .into());
                    }
                }
            },
            payment_types::ApplepaySessionTokenMetadata::ApplePay(apple_pay_metadata) => {
                logger::info!("Apple pay manual flow");

                let apple_pay_session_request = get_session_request_for_manual_apple_pay(
                    apple_pay_metadata.session_token_data.clone(),
                    header_payload.x_merchant_domain.clone(),
                );

                let merchant_business_country = apple_pay_metadata
                    .session_token_data
                    .merchant_business_country;
                (
                    apple_pay_metadata.payment_request_data,
                    apple_pay_session_request,
                    apple_pay_metadata.session_token_data.certificate.clone(),
                    apple_pay_metadata
                        .session_token_data
                        .certificate_keys
                        .clone(),
                    apple_pay_metadata.session_token_data.merchant_identifier,
                    merchant_business_country,
                    apple_pay_metadata.session_token_data.initiative_context,
                )
            }
        };

        // Get amount info for apple pay
        let amount_info = get_apple_pay_amount_info(
            payment_request_data.label.as_str(),
            router_data.request.to_owned(),
        )?;

        let required_billing_contact_fields = if business_profile
            .always_collect_billing_details_from_wallet_connector
            .unwrap_or(false)
        {
            Some(payment_types::ApplePayBillingContactFields(vec![
                payment_types::ApplePayAddressParameters::PostalAddress,
            ]))
        } else if business_profile
            .collect_billing_details_from_wallet_connector
            .unwrap_or(false)
        {
            let billing_variants = enums::FieldType::get_billing_variants();
            is_dynamic_fields_required(
                &state.conf.required_fields,
                enums::PaymentMethod::Wallet,
                enums::PaymentMethodType::ApplePay,
                connector.connector_name,
                billing_variants,
            )
            .then_some(payment_types::ApplePayBillingContactFields(vec![
                payment_types::ApplePayAddressParameters::PostalAddress,
            ]))
        } else {
            None
        };

        let required_shipping_contact_fields = if business_profile
            .always_collect_shipping_details_from_wallet_connector
            .unwrap_or(false)
        {
            Some(payment_types::ApplePayShippingContactFields(vec![
                payment_types::ApplePayAddressParameters::PostalAddress,
                payment_types::ApplePayAddressParameters::Phone,
                payment_types::ApplePayAddressParameters::Email,
            ]))
        } else if business_profile
            .collect_shipping_details_from_wallet_connector
            .unwrap_or(false)
        {
            let shipping_variants = enums::FieldType::get_shipping_variants();
            is_dynamic_fields_required(
                &state.conf.required_fields,
                enums::PaymentMethod::Wallet,
                enums::PaymentMethodType::ApplePay,
                connector.connector_name,
                shipping_variants,
            )
            .then_some(payment_types::ApplePayShippingContactFields(vec![
                payment_types::ApplePayAddressParameters::PostalAddress,
                payment_types::ApplePayAddressParameters::Phone,
                payment_types::ApplePayAddressParameters::Email,
            ]))
        } else {
            None
        };

        // If collect_shipping_details_from_wallet_connector is false, we check if
        // collect_billing_details_from_wallet_connector is true. If it is, then we pass the Email and Phone in
        // ApplePayShippingContactFields as it is a required parameter and ApplePayBillingContactFields
        // does not contain Email and Phone.
        let required_shipping_contact_fields_updated = if required_billing_contact_fields.is_some()
            && required_shipping_contact_fields.is_none()
        {
            Some(payment_types::ApplePayShippingContactFields(vec![
                payment_types::ApplePayAddressParameters::Phone,
                payment_types::ApplePayAddressParameters::Email,
            ]))
        } else {
            required_shipping_contact_fields
        };

        #[cfg(feature = "v1")]
        let wallet_blocking_config = business_profile
            .payment_method_blocking
            .as_ref()
            .and_then(|config| config.wallet.as_ref());
        #[cfg(feature = "v2")]
        let wallet_blocking_config = None;

        // Get apple pay payment request
        let applepay_payment_request = get_apple_pay_payment_request(
            amount_info,
            payment_request_data,
            router_data.request.to_owned(),
            apple_pay_merchant_identifier.as_str(),
            merchant_business_country,
            required_billing_contact_fields,
            required_shipping_contact_fields_updated,
            wallet_blocking_config,
        )?;

        let apple_pay_session_response = match (
            header_payload.browser_name.clone(),
            header_payload.x_client_platform.clone(),
        ) {
            (_, Some(common_enums::ClientPlatform::Web)) | (None, None) => {
                let apple_pay_session_request = apple_pay_session_request_optional
                    .attach_printable("Failed to obtain apple pay session request")?;
                let applepay_session_request = build_apple_pay_session_request(
                    state,
                    apple_pay_session_request.clone(),
                    apple_pay_merchant_cert.clone(),
                    apple_pay_merchant_cert_key.clone(),
                )?;

                let response = services::call_connector_api(
                    state,
                    applepay_session_request,
                    "create_apple_pay_session_token",
                    None,
                )
                .await;

                let updated_response = match (
                    response.as_ref().ok(),
                    header_payload.x_merchant_domain.clone(),
                ) {
                    (Some(Err(error)), Some(_)) => {
                        logger::error!(
                            "Retry apple pay session call with the merchant configured domain {error:?}"
                        );
                        let merchant_configured_domain = merchant_configured_domain_optional
                            .get_required_value("apple pay domain")
                            .attach_printable("Failed to get domain for apple pay session call")?;
                        let apple_pay_retry_session_request =
                            payment_types::ApplepaySessionRequest {
                                initiative_context: merchant_configured_domain,
                                ..apple_pay_session_request
                            };
                        let applepay_retry_session_request = build_apple_pay_session_request(
                            state,
                            apple_pay_retry_session_request,
                            apple_pay_merchant_cert,
                            apple_pay_merchant_cert_key,
                        )?;
                        services::call_connector_api(
                            state,
                            applepay_retry_session_request,
                            "create_apple_pay_session_token",
                            None,
                        )
                        .await
                    }
                    _ => response,
                };

                // logging the error if present in session call response
                log_session_response_if_error(&updated_response);
                updated_response
                    .ok()
                    .and_then(|apple_pay_res| {
                        apple_pay_res
                            .map(|res| {
                                let response: Result<
                                    serde_json::Value,
                                    Report<common_utils::errors::ParsingError>,
                                > = res.response.parse_struct("serde_json::Value");

                                // logging the parsing failed error
                                if let Err(error) = response.as_ref() {
                                    logger::error!(?error);
                                };

                                response.ok()
                            })
                            .ok()
                    })
                    .flatten()
            }
            _ => {
                logger::debug!("Skipping apple pay session call for non-web client platforms");
                None
            }
        };

        let session_response =
            apple_pay_session_response.map(payment_types::ApplePaySessionResponse::NoThirdPartySdk);

        create_apple_pay_session_response(
            router_data,
            session_response,
            Some(applepay_payment_request),
            connector.connector_name.to_string(),
            delayed_response,
            apple_pay_next_action,
            header_payload,
        )
    }
}

fn create_paze_session_token(
    router_data: &types::PaymentsSessionRouterData,
    _header_payload: hyperswitch_domain_models::payments::HeaderPayload,
) -> RouterResult<types::PaymentsSessionRouterData> {
    let paze_wallet_details = router_data
        .connector_wallets_details
        .clone()
        .parse_value::<payment_types::PazeSessionTokenData>("PazeSessionTokenData")
        .change_context(errors::ConnectorError::NoConnectorWalletDetails)
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "connector_wallets_details".into(),
            expected_format: "paze_metadata_format".to_string(),
        })?;
    let required_amount_type = StringMajorUnitForConnector;
    let transaction_currency_code = router_data.request.currency;
    let transaction_amount = required_amount_type
        .convert(router_data.request.minor_amount, transaction_currency_code)
        .change_context(errors::ApiErrorResponse::PreconditionFailed {
            message: "Failed to convert amount to string major unit for paze".to_string(),
        })?;
    Ok(types::PaymentsSessionRouterData {
        response: Ok(types::PaymentsResponseData::SessionResponse {
            session_token: payment_types::SessionToken::Paze(Box::new(
                payment_types::PazeSessionTokenResponse {
                    client_id: paze_wallet_details.data.client_id,
                    client_name: paze_wallet_details.data.client_name,
                    client_profile_id: paze_wallet_details.data.client_profile_id,
                    transaction_currency_code,
                    transaction_amount,
                    email_address: router_data.request.email.clone(),
                },
            )),
        }),
        ..router_data.clone()
    })
}

fn create_samsung_pay_session_token(
    state: &routes::SessionState,
    router_data: &types::PaymentsSessionRouterData,
    header_payload: hyperswitch_domain_models::payments::HeaderPayload,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
) -> RouterResult<types::PaymentsSessionRouterData> {
    let samsung_pay_session_token_data = router_data
        .connector_wallets_details
        .clone()
        .parse_value::<payment_types::SamsungPaySessionTokenData>("SamsungPaySessionTokenData")
        .change_context(errors::ConnectorError::NoConnectorWalletDetails)
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "connector_wallets_details".into(),
            expected_format: "samsung_pay_metadata_format".to_string(),
        })?;

    let required_amount_type = StringMajorUnitForConnector;
    let samsung_pay_amount = required_amount_type
        .convert(
            router_data.request.minor_amount,
            router_data.request.currency,
        )
        .change_context(errors::ApiErrorResponse::PreconditionFailed {
            message: "Failed to convert amount to string major unit for Samsung Pay".to_string(),
        })?;

    let merchant_domain = match header_payload.x_client_platform {
        Some(common_enums::ClientPlatform::Web) => Some(
            header_payload
                .x_merchant_domain
                .get_required_value("samsung pay domain")
                .attach_printable("Failed to get domain for samsung pay session call")?,
        ),
        _ => None,
    };

    let samsung_pay_wallet_details = match samsung_pay_session_token_data.data {
        payment_types::SamsungPayCombinedMetadata::MerchantCredentials(
            samsung_pay_merchant_credentials,
        ) => samsung_pay_merchant_credentials,
        payment_types::SamsungPayCombinedMetadata::ApplicationCredentials(
            _samsung_pay_application_credentials,
        ) => Err(errors::ApiErrorResponse::NotSupported {
            message: "Samsung Pay decryption flow with application credentials is not implemented"
                .to_owned(),
        })?,
    };

    let formatted_payment_id = router_data.payment_id.replace("_", "-");

    let billing_address_required = is_billing_address_required_to_be_collected_from_wallet(
        state,
        connector,
        business_profile,
        enums::PaymentMethodType::SamsungPay,
    );

    let shipping_address_required = is_shipping_address_required_to_be_collected_form_wallet(
        state,
        connector,
        business_profile,
        enums::PaymentMethodType::SamsungPay,
    );

    Ok(types::PaymentsSessionRouterData {
        response: Ok(types::PaymentsResponseData::SessionResponse {
            session_token: payment_types::SessionToken::SamsungPay(Box::new(
                payment_types::SamsungPaySessionTokenResponse {
                    version: "2".to_string(),
                    service_id: samsung_pay_wallet_details.service_id,
                    order_number: formatted_payment_id,
                    merchant_payment_information:
                        payment_types::SamsungPayMerchantPaymentInformation {
                            name: samsung_pay_wallet_details.merchant_display_name,
                            url: merchant_domain,
                            country_code: samsung_pay_wallet_details.merchant_business_country,
                        },
                    amount: payment_types::SamsungPayAmountDetails {
                        amount_format: payment_types::SamsungPayAmountFormat::FormatTotalPriceOnly,
                        currency_code: router_data.request.currency,
                        total_amount: samsung_pay_amount,
                    },
                    protocol: payment_types::SamsungPayProtocolType::Protocol3ds,
                    allowed_brands: samsung_pay_wallet_details.allowed_brands,
                    billing_address_required,
                    shipping_address_required,
                },
            )),
        }),
        ..router_data.clone()
    })
}

/// Function to determine whether the billing address is required to be collected from the wallet,
/// based on business profile settings, the payment method type, and the connector's required fields
/// for the specific payment method.
///
/// If `always_collect_billing_details_from_wallet_connector` is enabled, it indicates that the
/// billing address is always required to be collected from the wallet.
///
/// If only `collect_billing_details_from_wallet_connector` is enabled, the billing address will be
/// collected only if the connector required fields for the specific payment method type contain
/// the billing fields.
fn is_billing_address_required_to_be_collected_from_wallet(
    state: &routes::SessionState,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
    payment_method_type: enums::PaymentMethodType,
) -> bool {
    let always_collect_billing_details_from_wallet_connector = business_profile
        .always_collect_billing_details_from_wallet_connector
        .unwrap_or(false);

    if always_collect_billing_details_from_wallet_connector {
        always_collect_billing_details_from_wallet_connector
    } else if business_profile
        .collect_billing_details_from_wallet_connector
        .unwrap_or(false)
    {
        let billing_variants = enums::FieldType::get_billing_variants();

        is_dynamic_fields_required(
            &state.conf.required_fields,
            enums::PaymentMethod::Wallet,
            payment_method_type,
            connector.connector_name,
            billing_variants,
        )
    } else {
        false
    }
}

/// Function to determine whether the shipping address is required to be collected from the wallet,
/// based on business profile settings, the payment method type, and the connector required fields
/// for the specific payment method type.
///
/// If `always_collect_shipping_details_from_wallet_connector` is enabled, it indicates that the
/// shipping address is always required to be collected from the wallet.
///
/// If only `collect_shipping_details_from_wallet_connector` is enabled, the shipping address will be
/// collected only if the connector required fields for the specific payment method type contain
/// the shipping fields.
fn is_shipping_address_required_to_be_collected_form_wallet(
    state: &routes::SessionState,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
    payment_method_type: enums::PaymentMethodType,
) -> bool {
    let always_collect_shipping_details_from_wallet_connector = business_profile
        .always_collect_shipping_details_from_wallet_connector
        .unwrap_or(false);

    if always_collect_shipping_details_from_wallet_connector {
        always_collect_shipping_details_from_wallet_connector
    } else if business_profile
        .collect_shipping_details_from_wallet_connector
        .unwrap_or(false)
    {
        let shipping_variants = enums::FieldType::get_shipping_variants();

        is_dynamic_fields_required(
            &state.conf.required_fields,
            enums::PaymentMethod::Wallet,
            payment_method_type,
            connector.connector_name,
            shipping_variants,
        )
    } else {
        false
    }
}

fn get_session_request_for_simplified_apple_pay(
    apple_pay_merchant_identifier: String,
    session_token_data: payment_types::SessionTokenForSimplifiedApplePay,
) -> payment_types::ApplepaySessionRequest {
    payment_types::ApplepaySessionRequest {
        merchant_identifier: apple_pay_merchant_identifier,
        display_name: "Apple pay".to_string(),
        initiative: "web".to_string(),
        initiative_context: session_token_data.initiative_context,
    }
}

fn get_session_request_for_manual_apple_pay(
    session_token_data: payment_types::SessionTokenInfo,
    merchant_domain: Option<String>,
) -> RouterResult<payment_types::ApplepaySessionRequest> {
    let initiative_context = merchant_domain
        .or_else(|| session_token_data.initiative_context.clone())
        .get_required_value("apple pay domain")
        .attach_printable("Failed to get domain for apple pay session call")?;

    Ok(payment_types::ApplepaySessionRequest {
        merchant_identifier: session_token_data.merchant_identifier.clone(),
        display_name: session_token_data.display_name.clone(),
        initiative: session_token_data.initiative.to_string(),
        initiative_context,
    })
}

fn get_apple_pay_amount_info(
    label: &str,
    session_data: types::PaymentsSessionData,
) -> RouterResult<payment_types::AmountInfo> {
    let required_amount_type = StringMajorUnitForConnector;
    let apple_pay_amount = required_amount_type
        .convert(session_data.minor_amount, session_data.currency)
        .change_context(errors::ApiErrorResponse::PreconditionFailed {
            message: "Failed to convert amount to string major unit for applePay".to_string(),
        })?;
    let amount_info = payment_types::AmountInfo {
        label: label.to_string(),
        total_type: Some("final".to_string()),
        amount: apple_pay_amount,
    };

    Ok(amount_info)
}

#[allow(clippy::too_many_arguments)]
fn get_apple_pay_payment_request(
    amount_info: payment_types::AmountInfo,
    payment_request_data: payment_types::PaymentRequestMetadata,
    session_data: types::PaymentsSessionData,
    merchant_identifier: &str,
    merchant_business_country: Option<api_models::enums::CountryAlpha2>,
    required_billing_contact_fields: Option<payment_types::ApplePayBillingContactFields>,
    required_shipping_contact_fields: Option<payment_types::ApplePayShippingContactFields>,
    wallet_blocking_config: Option<&diesel_models::business_profile::WalletBlockingConfig>,
) -> RouterResult<payment_types::ApplePayPaymentRequest> {
    let merchant_capabilities = apply_wallet_blocking_to_apple_pay_capabilities(
        payment_request_data.merchant_capabilities,
        wallet_blocking_config,
    );

    let applepay_payment_request = payment_types::ApplePayPaymentRequest {
        country_code: merchant_business_country.or(session_data.country).ok_or(
            errors::ApiErrorResponse::MissingRequiredField {
                field_name: "country_code".into(),
            },
        )?,
        currency_code: session_data.currency,
        total: amount_info,
        merchant_capabilities: Some(merchant_capabilities),
        supported_networks: Some(payment_request_data.supported_networks),
        merchant_identifier: Some(merchant_identifier.to_string()),
        required_billing_contact_fields,
        required_shipping_contact_fields,
        recurring_payment_request: session_data.apple_pay_recurring_details,
    };
    Ok(applepay_payment_request)
}

/// If credit cards are blocked, add "supportsDebit" capability
fn apply_wallet_blocking_to_apple_pay_capabilities(
    mut capabilities: Vec<String>,
    wallet_blocking_config: Option<&diesel_models::business_profile::WalletBlockingConfig>,
) -> Vec<String> {
    if let Some(wallet_config) = wallet_blocking_config {
        if wallet_config.is_credit_blocked_for_apple_pay() {
            capabilities.push("supportsDebit".to_string());
        }
    }
    capabilities
}

fn get_google_pay_card_type_restrictions(
    wallet_blocking_config: Option<&diesel_models::business_profile::WalletBlockingConfig>,
) -> Option<bool> {
    wallet_blocking_config.and_then(|wallet_config| {
        if wallet_config.is_credit_blocked_for_google_pay() {
            Some(false)
        } else {
            None
        }
    })
}

fn create_apple_pay_session_response(
    router_data: &types::PaymentsSessionRouterData,
    session_response: Option<payment_types::ApplePaySessionResponse>,
    apple_pay_payment_request: Option<payment_types::ApplePayPaymentRequest>,
    connector_name: String,
    delayed_response: bool,
    next_action: payment_types::NextActionCall,
    header_payload: hyperswitch_domain_models::payments::HeaderPayload,
) -> RouterResult<types::PaymentsSessionRouterData> {
    match session_response {
        Some(response) => Ok(types::PaymentsSessionRouterData {
            response: Ok(types::PaymentsResponseData::SessionResponse {
                session_token: payment_types::SessionToken::ApplePay(Box::new(
                    payment_types::ApplepaySessionTokenResponse {
                        session_token_data: Some(response),
                        payment_request_data: apple_pay_payment_request,
                        connector: connector_name,
                        delayed_session_token: delayed_response,
                        sdk_next_action: {
                            payment_types::SdkNextAction {
                                next_action,
                                should_block_confirm: None,
                            }
                        },
                        connector_reference_id: None,
                        connector_sdk_public_key: None,
                        connector_merchant_id: None,
                    },
                )),
            }),
            ..router_data.clone()
        }),
        None => {
            match (
                header_payload.browser_name,
                header_payload.x_client_platform,
            ) {
                (_, Some(common_enums::ClientPlatform::Web)) | (None, None) => {
                    Ok(types::PaymentsSessionRouterData {
                        response: Ok(types::PaymentsResponseData::SessionResponse {
                            session_token: payment_types::SessionToken::NoSessionTokenReceived,
                        }),
                        ..router_data.clone()
                    })
                }
                _ => Ok(types::PaymentsSessionRouterData {
                    response: Ok(types::PaymentsResponseData::SessionResponse {
                        session_token: payment_types::SessionToken::ApplePay(Box::new(
                            payment_types::ApplepaySessionTokenResponse {
                                session_token_data: None,
                                payment_request_data: apple_pay_payment_request,
                                connector: connector_name,
                                delayed_session_token: delayed_response,
                                sdk_next_action: {
                                    payment_types::SdkNextAction {
                                        next_action,
                                        should_block_confirm: None,
                                    }
                                },
                                connector_reference_id: None,
                                connector_sdk_public_key: None,
                                connector_merchant_id: None,
                            },
                        )),
                    }),
                    ..router_data.clone()
                }),
            }
        }
    }
}

/// Whether the SDK should call eligiblity check for this wallet.
async fn resolve_wallet_eligibility_next_action(
    state: &routes::SessionState,
    router_data: &types::PaymentsSessionRouterData,
    business_profile: &domain::Profile,
) -> payment_types::NextActionCall {
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(business_profile.merchant_id.clone().into())
        .with_provider_merchant_id(
            hyperswitch_domain_models::platform::ProviderMerchantId::new(
                business_profile.merchant_id.clone(),
            ),
        )
        .with_profile_id(business_profile.get_id().clone());

    let should_perform_eligibility = dimensions
        .get_should_perform_eligibility(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            router_data.customer_id.as_ref(),
        )
        .await;

    if should_perform_eligibility {
        payment_types::NextActionCall::EligibilityCheck
    } else {
        payment_types::NextActionCall::Confirm
    }
}

/// Builds the Google Pay object for the future merchant-initiated charges that the merchant sent.
/// At most one of the two is returned, because Google Pay accepts only one in a request.
fn get_google_pay_mit_transaction_info(
    session_data: &types::PaymentsSessionData,
    is_supported_by_connector: bool,
) -> RouterResult<(
    Option<payment_types::GpayRecurringTransactionInfo>,
    Option<payment_types::GpayDeferredTransactionInfo>,
)> {
    let mit_transaction_info = session_data
        .google_pay_mit_details
        .clone()
        .filter(|_| is_supported_by_connector)
        .map(|details| {
            payment_types::GpayMitTransactionInfo::try_new(
                details,
                session_data.country.unwrap_or_default(),
                session_data.currency,
            )
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::PreconditionFailed {
            message: "Failed to convert amount to string major unit for googlePay".to_string(),
        })?;

    Ok(match mit_transaction_info {
        Some(payment_types::GpayMitTransactionInfo::Recurring(info)) => (Some(info), None),
        Some(payment_types::GpayMitTransactionInfo::Deferred(info)) => (None, Some(info)),
        None => (None, None),
    })
}

async fn create_gpay_session_token(
    state: &routes::SessionState,
    router_data: &types::PaymentsSessionRouterData,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
) -> RouterResult<types::PaymentsSessionRouterData> {
    // connector_wallet_details is being parse into admin types to check specifically if google_pay field is present
    // this is being done because apple_pay details from metadata is also being filled into connector_wallets_details
    let google_pay_wallets_details = router_data
        .connector_wallets_details
        .clone()
        .parse_value::<admin_types::ConnectorWalletDetails>("ConnectorWalletDetails")
        .change_context(errors::ConnectorError::NoConnectorWalletDetails)
        .attach_printable(format!(
            "cannot parse connector_wallets_details from the given value {:?}",
            router_data.connector_wallets_details
        ))
        .map_err(|err| {
            logger::debug!(
                "Failed to parse connector_wallets_details for google_pay flow: {:?}",
                err
            );
        })
        .ok()
        .and_then(|connector_wallets_details| connector_wallets_details.google_pay);
    let connector_metadata = router_data.connector_meta_data.clone();
    let delayed_response = is_session_response_delayed(state, connector);
    let google_pay_next_action =
        resolve_wallet_eligibility_next_action(state, router_data, business_profile).await;

    if delayed_response {
        Ok(types::PaymentsSessionRouterData {
            response: Ok(types::PaymentsResponseData::SessionResponse {
                session_token: payment_types::SessionToken::GooglePay(Box::new(
                    payment_types::GpaySessionTokenResponse::ThirdPartyResponse(
                        payment_types::GooglePayThirdPartySdk {
                            delayed_session_token: true,
                            connector: connector.connector_name.to_string(),
                            sdk_next_action: payment_types::SdkNextAction {
                                next_action: google_pay_next_action.clone(),
                                should_block_confirm: None,
                            },
                        },
                    ),
                )),
            }),
            ..router_data.clone()
        })
    } else {
        let is_billing_details_required = is_billing_address_required_to_be_collected_from_wallet(
            state,
            connector,
            business_profile,
            enums::PaymentMethodType::GooglePay,
        );

        let required_amount_type = StringMajorUnitForConnector;
        let google_pay_amount = required_amount_type
            .convert(
                router_data.request.minor_amount,
                router_data.request.currency,
            )
            .change_context(errors::ApiErrorResponse::PreconditionFailed {
                message: "Failed to convert amount to string major unit for googlePay".to_string(),
            })?;
        let session_data = router_data.request.clone();
        let transaction_info = payment_types::GpayTransactionInfo {
            country_code: session_data.country.unwrap_or_default(),
            currency_code: router_data.request.currency,
            total_price_status: "Final".to_string(),
            total_price: google_pay_amount,
        };

        let (recurring_transaction_info, deferred_transaction_info) =
            get_google_pay_mit_transaction_info(
                &router_data.request,
                connector.connector.is_google_pay_mit_supported(),
            )?;

        let required_shipping_contact_fields =
            is_shipping_address_required_to_be_collected_form_wallet(
                state,
                connector,
                business_profile,
                enums::PaymentMethodType::GooglePay,
            );

        #[cfg(feature = "v1")]
        let wallet_blocking_config = business_profile
            .payment_method_blocking
            .as_ref()
            .and_then(|config| config.wallet.as_ref());
        #[cfg(feature = "v2")]
        let wallet_blocking_config = None;

        if google_pay_wallets_details.is_some() {
            let gpay_data = router_data
                .connector_wallets_details
                .clone()
                .parse_value::<payment_types::GooglePayWalletDetails>("GooglePayWalletDetails")
                .change_context(errors::ConnectorError::NoConnectorWalletDetails)
                .attach_printable(format!(
                    "cannot parse gpay connector_wallets_details from the given value {:?}",
                    router_data.connector_wallets_details
                ))
                .change_context(errors::ApiErrorResponse::InvalidDataFormat {
                    field_name: "connector_wallets_details".into(),
                    expected_format: "gpay_connector_wallets_details_format".to_string(),
                })?;

            let (provider_details, cards) = (
                gpay_data.google_pay.provider_details,
                gpay_data.google_pay.cards,
            );
            let payment_types::GooglePayProviderDetails::GooglePayMerchantDetails(gpay_info) =
                provider_details.clone();

            let gpay_allowed_payment_methods = get_allowed_payment_methods_from_cards(
                state,
                &router_data.merchant_id,
                cards,
                &gpay_info.merchant_info.tokenization_specification,
                is_billing_details_required,
                wallet_blocking_config,
            )?;

            let google_pay_merchant_id =
                resolve_google_pay_merchant_id(state, &gpay_info.merchant_info);

            Ok(types::PaymentsSessionRouterData {
                response: Ok(types::PaymentsResponseData::SessionResponse {
                    session_token: payment_types::SessionToken::GooglePay(Box::new(
                        payment_types::GpaySessionTokenResponse::GooglePaySession(
                            payment_types::GooglePaySessionResponse {
                                merchant_info: payment_types::GpayMerchantInfo {
                                    merchant_name: gpay_info.merchant_info.merchant_name,
                                    merchant_id: google_pay_merchant_id,
                                },
                                allowed_payment_methods: vec![gpay_allowed_payment_methods],
                                transaction_info,
                                recurring_transaction_info,
                                deferred_transaction_info,
                                connector: connector.connector_name.to_string(),
                                sdk_next_action: payment_types::SdkNextAction {
                                    next_action: google_pay_next_action.clone(),
                                    should_block_confirm: None,
                                },
                                delayed_session_token: false,
                                secrets: None,
                                shipping_address_required: required_shipping_contact_fields,
                                // We pass Email as a required field irrespective of
                                // collect_billing_details_from_wallet_connector or
                                // collect_shipping_details_from_wallet_connector as it is common to both.
                                email_required: required_shipping_contact_fields
                                    || is_billing_details_required,
                                shipping_address_parameters:
                                    api_models::payments::GpayShippingAddressParameters {
                                        phone_number_required: required_shipping_contact_fields,
                                    },
                            },
                        ),
                    )),
                }),
                ..router_data.clone()
            })
        } else {
            let billing_address_parameters = is_billing_details_required.then_some(
                payment_types::GpayBillingAddressParameters {
                    phone_number_required: is_billing_details_required,
                    format: payment_types::GpayBillingAddressFormat::FULL,
                },
            );

            let gpay_data = connector_metadata
                .clone()
                .parse_value::<payment_types::GpaySessionTokenData>("GpaySessionTokenData")
                .change_context(errors::ConnectorError::NoConnectorMetaData)
                .attach_printable(format!(
                    "cannot parse gpay metadata from the given value {connector_metadata:?}"
                ))
                .change_context(errors::ApiErrorResponse::InvalidDataFormat {
                    field_name: "connector_metadata".into(),
                    expected_format: "gpay_metadata_format".to_string(),
                })?;
            let gpay_data = match gpay_data.google_pay.data {
                Some(data) => data,
                None => {
                    if gpay_data.google_pay.is_predecrypted_token_supported() {
                        return Ok(types::PaymentsSessionRouterData {
                            response: Ok(types::PaymentsResponseData::SessionResponse {
                                session_token: payment_types::SessionToken::NoSessionTokenReceived,
                            }),
                            ..router_data.clone()
                        });
                    }
                    return Err(errors::ApiErrorResponse::InvalidDataFormat {
                        field_name: "connector_metadata".into(),
                        expected_format: "GpayMetadata".to_string(),
                    }
                    .into());
                }
            };

            let allow_credit_cards = get_google_pay_card_type_restrictions(wallet_blocking_config);

            let gpay_allowed_payment_methods = gpay_data
                .allowed_payment_methods
                .into_iter()
                .map(
                    |allowed_payment_methods| payment_types::GpayAllowedPaymentMethods {
                        parameters: payment_types::GpayAllowedMethodsParameters {
                            billing_address_required: Some(is_billing_details_required),
                            billing_address_parameters: billing_address_parameters.clone(),
                            allow_credit_cards,
                            ..allowed_payment_methods.parameters
                        },
                        tokenization_specification: payment_types::GpayTokenizationSpecification {
                            parameters: payment_types::GpayTokenParameters {
                                stripe_publishable_key: construct_stripe_publishable_key(
                                    &allowed_payment_methods
                                        .tokenization_specification
                                        .parameters,
                                    router_data,
                                )
                                .expose_option(),
                                ..allowed_payment_methods
                                    .tokenization_specification
                                    .parameters
                            },
                            ..allowed_payment_methods.tokenization_specification
                        },
                        ..allowed_payment_methods
                    },
                )
                .collect();

            Ok(types::PaymentsSessionRouterData {
                response: Ok(types::PaymentsResponseData::SessionResponse {
                    session_token: payment_types::SessionToken::GooglePay(Box::new(
                        payment_types::GpaySessionTokenResponse::GooglePaySession(
                            payment_types::GooglePaySessionResponse {
                                merchant_info: gpay_data.merchant_info,
                                allowed_payment_methods: gpay_allowed_payment_methods,
                                transaction_info,
                                recurring_transaction_info,
                                deferred_transaction_info,
                                connector: connector.connector_name.to_string(),
                                sdk_next_action: payment_types::SdkNextAction {
                                    next_action: google_pay_next_action,
                                    should_block_confirm: None,
                                },
                                delayed_session_token: false,
                                secrets: None,
                                shipping_address_required: required_shipping_contact_fields,
                                // We pass Email as a required field irrespective of
                                // collect_billing_details_from_wallet_connector or
                                // collect_shipping_details_from_wallet_connector as it is common to both.
                                email_required: required_shipping_contact_fields
                                    || is_billing_details_required,
                                shipping_address_parameters:
                                    api_models::payments::GpayShippingAddressParameters {
                                        phone_number_required: required_shipping_contact_fields,
                                    },
                            },
                        ),
                    )),
                }),
                ..router_data.clone()
            })
        }
    }
}

/// Card Type for Google Pay Allowerd Payment Methods
pub(crate) const CARD: &str = "CARD";

fn get_allowed_payment_methods_from_cards(
    state: &routes::SessionState,
    merchant_id: &common_utils::id_type::MerchantId,
    gpay_cards: payment_types::GpayAllowedMethodsParameters,
    gpay_token_specific_data: &payment_types::GooglePayTokenizationSpecification,
    is_billing_details_required: bool,
    wallet_blocking_config: Option<&diesel_models::business_profile::WalletBlockingConfig>,
) -> RouterResult<payment_types::GpayAllowedPaymentMethods> {
    let billing_address_parameters =
        is_billing_details_required.then_some(payment_types::GpayBillingAddressParameters {
            phone_number_required: is_billing_details_required,
            format: payment_types::GpayBillingAddressFormat::FULL,
        });

    let allow_credit_cards = get_google_pay_card_type_restrictions(wallet_blocking_config);

    let tokenization_specification = resolve_google_pay_tokenization_specification(
        state,
        merchant_id,
        gpay_token_specific_data,
    )?;

    Ok(payment_types::GpayAllowedPaymentMethods {
        parameters: payment_types::GpayAllowedMethodsParameters {
            billing_address_required: Some(is_billing_details_required),
            billing_address_parameters: billing_address_parameters.clone(),
            allow_credit_cards,
            ..gpay_cards
        },
        payment_method_type: CARD.to_string(),
        tokenization_specification,
    })
}

/// Resolve the tokenization specification that is sent to the Google Pay SDK.
///
/// `INTERNAL_GATEWAY` is a Hyperswitch internal marker and is not a tokenization type Google
/// understands, so it is resolved here into a `PAYMENT_GATEWAY` specification pointing at
/// Hyperswitch's own registered gateway. The card is then encrypted to a key we hold, which is
/// what lets the merchant onboard without registering a keypair of its own.
///
/// `DIRECT` and `PAYMENT_GATEWAY` are passed through exactly as the merchant configured them.
fn resolve_google_pay_tokenization_specification(
    state: &routes::SessionState,
    merchant_id: &common_utils::id_type::MerchantId,
    gpay_token_specific_data: &payment_types::GooglePayTokenizationSpecification,
) -> RouterResult<payment_types::GpayTokenizationSpecification> {
    match gpay_token_specific_data.tokenization_type {
        payment_types::GooglePayTokenizationType::InternalGateway => {
            // A missing gateway id is a hard error rather than a silent skip: the SDK would
            // otherwise raise a payment sheet whose token nothing can decrypt.
            let gateway = state
                .google_pay_gateway_id()
                .ok_or(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "google_pay_decrypt_keys.google_pay_gateway_id is not configured, cannot \
                     serve an INTERNAL_GATEWAY google pay session",
                )?;

            Ok(payment_types::GpayTokenizationSpecification {
                token_specification_type:
                    payment_types::GooglePayTokenizationSpecificationType::from(
                        gpay_token_specific_data.tokenization_type,
                    ),
                parameters: payment_types::GpayTokenParameters {
                    gateway: Some(gateway),
                    // The Hyperswitch merchant id keeps each merchant individually identifiable
                    // in the token, which a fixed constant would not.
                    gateway_merchant_id: Some(merchant_id.get_string_repr().to_owned()),
                    // A gateway specification carries no public key, and therefore no protocol
                    // version.
                    protocol_version: None,
                    public_key: None,
                    stripe_publishable_key: None,
                    stripe_version: None,
                },
            })
        }
        payment_types::GooglePayTokenizationType::Direct
        | payment_types::GooglePayTokenizationType::PaymentGateway => {
            let token_specification_type =
                payment_types::GooglePayTokenizationSpecificationType::from(
                    gpay_token_specific_data.tokenization_type,
                );

            let protocol_version: Option<String> = gpay_token_specific_data
                .parameters
                .public_key
                .as_ref()
                .map(|_| PROTOCOL.to_string());

            Ok(payment_types::GpayTokenizationSpecification {
                token_specification_type,
                parameters: payment_types::GpayTokenParameters {
                    protocol_version,
                    public_key: gpay_token_specific_data.parameters.public_key.clone(),
                    gateway: gpay_token_specific_data.parameters.gateway.clone(),
                    gateway_merchant_id: gpay_token_specific_data
                        .parameters
                        .gateway_merchant_id
                        .clone()
                        .expose_option(),
                    stripe_publishable_key: gpay_token_specific_data
                        .parameters
                        .stripe_publishable_key
                        .clone()
                        .expose_option(),
                    stripe_version: gpay_token_specific_data
                        .parameters
                        .stripe_version
                        .clone()
                        .expose_option(),
                },
            })
        }
    }
}

/// Google Pay merchant id sent back to the SDK.
///
/// Under `INTERNAL_GATEWAY` the merchant chooses whether to register with the Google Pay Business
/// Console itself. If it did, its own id is used exactly as under `DIRECT`; if it did not, the
/// common Hyperswitch merchant id from config is substituted. Both are supported configurations.
///
/// Never applied to `DIRECT` or `PAYMENT_GATEWAY`: substituting our merchant id into a merchant's
/// own integration would change who Google treats as the merchant of record.
fn resolve_google_pay_merchant_id(
    state: &routes::SessionState,
    merchant_info: &payment_types::GooglePayMerchantInfo,
) -> Option<String> {
    match merchant_info.merchant_id.clone() {
        Some(merchant_id) => Some(merchant_id),
        None => match merchant_info.tokenization_specification.tokenization_type {
            payment_types::GooglePayTokenizationType::InternalGateway => {
                match state
                    .conf
                    .google_pay_decrypt_keys
                    .as_ref()
                    .and_then(|google_pay_keys| {
                        google_pay_keys
                            .get_inner()
                            .google_pay_common_merchant_id
                            .clone()
                    })
                    .map(|merchant_id| merchant_id.expose())
                {
                    Some(common_merchant_id) => Some(common_merchant_id),
                    None => {
                        logger::warn!(
                            "google_pay_common_merchant_id is not configured and the merchant \
                             did not supply a merchant_id, the google pay sheet will be raised \
                             without one"
                        );
                        None
                    }
                }
            }
            payment_types::GooglePayTokenizationType::Direct
            | payment_types::GooglePayTokenizationType::PaymentGateway => None,
        },
    }
}

fn construct_stripe_publishable_key(
    gpay_token_specific_parameters: &payment_types::GpayTokenParameters,
    router_data: &types::PaymentsSessionRouterData,
) -> Option<hyperswitch_masking::Secret<String>> {
    let suffix =
        if let Some(common_types::payments::SplitPaymentsRequest::StripeSplitPayment(stripe)) =
            &router_data.request.split_payments
        {
            if stripe.charge_type
                == common_enums::PaymentChargeType::Stripe(common_enums::StripeChargeType::Direct)
            {
                format!("/{}", stripe.transfer_account_id)
            } else {
                String::new()
            }
        } else {
            String::new()
        };

    gpay_token_specific_parameters
        .stripe_publishable_key
        .clone()
        .map(|key| hyperswitch_masking::Secret::new(format!("{}{}", key, suffix)))
}

fn is_session_response_delayed(
    state: &routes::SessionState,
    connector: &api::ConnectorData,
) -> bool {
    let connectors_with_delayed_response = &state
        .conf
        .delayed_session_response
        .connectors_with_delayed_session_response;

    connectors_with_delayed_response.contains(&connector.connector_name)
}

fn log_session_response_if_error(
    response: &Result<Result<types::Response, types::Response>, Report<errors::ApiClientError>>,
) {
    if let Err(error) = response.as_ref() {
        logger::error!(?error);
    };
    response
        .as_ref()
        .ok()
        .map(|res| res.as_ref().map_err(|error| logger::error!(?error)));
}

#[async_trait]
pub trait RouterDataSession
where
    Self: Sized,
{
    #[allow(clippy::too_many_arguments)]
    async fn decide_flow<'a, 'b>(
        &'b self,
        state: &'a routes::SessionState,
        connector: &api::ConnectorData,
        _confirm: Option<bool>,
        call_connector_action: payments::CallConnectorAction,
        business_profile: &domain::Profile,
        header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        gateway_context: gateway_context::RouterGatewayContext,
    ) -> RouterResult<Self>;
}

fn create_paypal_sdk_session_token(
    _state: &routes::SessionState,
    router_data: &types::PaymentsSessionRouterData,
    connector: &api::ConnectorData,
    _business_profile: &domain::Profile,
) -> RouterResult<types::PaymentsSessionRouterData> {
    let connector_metadata = router_data.connector_meta_data.clone();

    let paypal_sdk_data = connector_metadata
        .clone()
        .parse_value::<payment_types::PaypalSdkSessionTokenData>("PaypalSdkSessionTokenData")
        .change_context(errors::ConnectorError::NoConnectorMetaData)
        .attach_printable(format!(
            "cannot parse paypal_sdk metadata from the given value {connector_metadata:?}"
        ))
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "connector_metadata".into(),
            expected_format: "paypal_sdk_metadata_format".to_string(),
        })?;

    Ok(types::PaymentsSessionRouterData {
        response: Ok(types::PaymentsResponseData::SessionResponse {
            session_token: payment_types::SessionToken::Paypal(Box::new(
                payment_types::PaypalSessionTokenResponse {
                    connector: connector.connector_name.to_string(),
                    session_token: paypal_sdk_data.data.client_id,
                    sdk_next_action: payment_types::SdkNextAction {
                        next_action: payment_types::NextActionCall::PostSessionTokens,
                        should_block_confirm: None,
                    },
                    data_user_id_token: None,
                    client_token: None,
                    transaction_info: None,
                    currency: Some(router_data.request.currency),
                    intent: router_data
                        .request
                        .capture_method
                        .map(PaypalCaptureMethod::from),
                },
            )),
        }),
        ..router_data.clone()
    })
}

async fn create_amazon_pay_session_token(
    router_data: &types::PaymentsSessionRouterData,
    state: &routes::SessionState,
) -> RouterResult<types::PaymentsSessionRouterData> {
    let amazon_pay_session_token_data = router_data
        .connector_wallets_details
        .clone()
        .parse_value::<payment_types::AmazonPaySessionTokenData>("AmazonPaySessionTokenData")
        .change_context(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "merchant_id or store_id".into(),
        })?;
    let amazon_pay_metadata = amazon_pay_session_token_data.data;
    let merchant_id = amazon_pay_metadata.merchant_id;
    let store_id = amazon_pay_metadata.store_id;
    let amazonpay_supported_currencies =
        payments::cards::list_countries_currencies_for_connector_payment_method_util(
            state.conf.pm_filters.clone(),
            enums::Connector::Amazonpay,
            enums::PaymentMethodType::AmazonPay,
        )
        .await
        .currencies;
    // currently supports only the US region hence USD is the only supported currency
    payment_types::AmazonPayDeliveryOptions::validate_currency(
        router_data.request.currency,
        amazonpay_supported_currencies.clone(),
    )
    .change_context(errors::ApiErrorResponse::CurrencyNotSupported {
        message: "USD is the only supported currency.".to_string(),
    })?;
    let ledger_currency = router_data.request.currency;
    // currently supports only the 'automatic' capture_method
    let payment_intent = payment_types::AmazonPayPaymentIntent::AuthorizeWithCapture;
    let required_amount_type = StringMajorUnitForConnector;
    let total_tax_amount = required_amount_type
        .convert(
            router_data.request.order_tax_amount.unwrap_or_default(),
            router_data.request.currency,
        )
        .change_context(errors::ApiErrorResponse::AmountConversionFailed {
            amount_type: "StringMajorUnit",
        })?;
    let total_base_amount = required_amount_type
        .convert(
            router_data.request.minor_amount,
            router_data.request.currency,
        )
        .change_context(errors::ApiErrorResponse::AmountConversionFailed {
            amount_type: "StringMajorUnit",
        })?;

    let delivery_options_request = router_data
        .request
        .metadata
        .clone()
        .and_then(|metadata| {
            metadata
                .expose()
                .get("delivery_options")
                .and_then(|value| value.as_array().cloned())
        })
        .ok_or(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "metadata.delivery_options".into(),
        })?;

    let mut delivery_options =
        payment_types::AmazonPayDeliveryOptions::parse_delivery_options_request(
            &delivery_options_request,
        )
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "delivery_options".into(),
            expected_format: r#""delivery_options": [{"id": String, "price": {"amount": Number, "currency_code": String}, "shipping_method":{"shipping_method_name": String, "shipping_method_code": String}, "is_default": Boolean}]"#.to_string(),
        })?;

    let default_amount = payment_types::AmazonPayDeliveryOptions::get_default_delivery_amount(
        delivery_options.clone(),
    )
    .change_context(errors::ApiErrorResponse::InvalidDataValue {
        field_name: "is_default".into(),
    })?;

    for option in &delivery_options {
        payment_types::AmazonPayDeliveryOptions::validate_currency(
            option.price.currency_code,
            amazonpay_supported_currencies.clone(),
        )
        .change_context(errors::ApiErrorResponse::CurrencyNotSupported {
            message: "USD is the only supported currency.".to_string(),
        })?;
    }

    payment_types::AmazonPayDeliveryOptions::insert_display_amount(
        &mut delivery_options,
        router_data.request.currency,
    )
    .change_context(errors::ApiErrorResponse::AmountConversionFailed {
        amount_type: "StringMajorUnit",
    })?;

    let total_shipping_amount = match router_data.request.shipping_cost {
        Some(shipping_cost) => {
            if shipping_cost == default_amount {
                required_amount_type
                    .convert(shipping_cost, router_data.request.currency)
                    .change_context(errors::ApiErrorResponse::AmountConversionFailed {
                        amount_type: "StringMajorUnit",
                    })?
            } else {
                return Err(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "shipping_cost".into(),
                })
                .attach_printable(format!(
                    "Provided shipping_cost ({shipping_cost}) does not match the default delivery amount ({default_amount})"
                ));
            }
        }
        None => {
            return Err(errors::ApiErrorResponse::MissingRequiredField {
                field_name: "shipping_cost".into(),
            }
            .into());
        }
    };

    Ok(types::PaymentsSessionRouterData {
        response: Ok(types::PaymentsResponseData::SessionResponse {
            session_token: payment_types::SessionToken::AmazonPay(Box::new(
                payment_types::AmazonPaySessionTokenResponse {
                    merchant_id,
                    ledger_currency,
                    store_id,
                    payment_intent,
                    total_shipping_amount,
                    total_tax_amount,
                    total_base_amount,
                    delivery_options,
                },
            )),
        }),
        ..router_data.clone()
    })
}

#[async_trait]
impl RouterDataSession for types::PaymentsSessionRouterData {
    async fn decide_flow<'a, 'b>(
        &'b self,
        state: &'a routes::SessionState,
        connector: &api::ConnectorData,
        _confirm: Option<bool>,
        call_connector_action: payments::CallConnectorAction,
        business_profile: &domain::Profile,
        header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        gateway_context: gateway_context::RouterGatewayContext,
    ) -> RouterResult<Self> {
        match connector.get_token {
            api::GetToken::GpayMetadata => {
                create_gpay_session_token(state, self, connector, business_profile).await
            }
            api::GetToken::SamsungPayMetadata => create_samsung_pay_session_token(
                state,
                self,
                header_payload,
                connector,
                business_profile,
            ),
            api::GetToken::ApplePayMetadata => {
                create_applepay_session_token(
                    state,
                    self,
                    connector,
                    business_profile,
                    header_payload,
                )
                .await
            }
            api::GetToken::PaypalSdkMetadata => {
                create_paypal_sdk_session_token(state, self, connector, business_profile)
            }
            api::GetToken::PazeMetadata => create_paze_session_token(self, header_payload),
            api::GetToken::Connector => {
                let connector_integration: services::BoxedPaymentConnectorIntegrationInterface<
                    api::Session,
                    types::PaymentsSessionData,
                    types::PaymentsResponseData,
                > = connector.connector.get_connector_integration();
                let resp = gateway::execute_payment_gateway(
                    state,
                    connector_integration,
                    self,
                    call_connector_action,
                    None,
                    None,
                    gateway_context,
                )
                .await
                .to_payment_failed_response()?;

                Ok(resp)
            }
            api::GetToken::AmazonPayMetadata => create_amazon_pay_session_token(self, state).await,
        }
    }
}
