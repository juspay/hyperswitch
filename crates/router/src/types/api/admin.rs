use std::collections::HashMap;

#[cfg(feature = "v2")]
pub use api_models::admin;
pub use api_models::{
    admin::{
        MaskedHeaders, MerchantAccountCreate, MerchantAccountDeleteResponse,
        MerchantAccountResponse, MerchantAccountUpdate, MerchantConnectorCreate,
        MerchantConnectorDeleteResponse, MerchantConnectorDetails, MerchantConnectorDetailsWrap,
        MerchantConnectorId, MerchantConnectorResponse, MerchantDetails, MerchantId,
        PaymentMethodsEnabled, ProfileCreate, ProfileResponse, ProfileUpdate, ToggleAllKVRequest,
        ToggleAllKVResponse, ToggleKVRequest, ToggleKVResponse,
    },
    organization::{
        ConvertOrganizationToPlatformRequest, ConvertOrganizationToPlatformResponse,
        OrganizationCreateRequest, OrganizationId, OrganizationResponse, OrganizationUpdateRequest,
    },
};
use common_utils::{ext_traits::ValueExt, types::keymanager as km_types};
use diesel_models::{business_profile::CardTestingGuardConfig, organization::OrganizationBridge};
use error_stack::ResultExt;
use hyperswitch_domain_models::merchant_key_store::MerchantKeyStore;
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};

use crate::{
    consts,
    core::errors,
    routes::SessionState,
    types::{
        domain::{
            self,
            types::{self as domain_types, AsyncLift},
        },
        transformers::{ForeignInto, ForeignTryFrom},
        ForeignFrom,
    },
    utils,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ProfileAcquirerConfigs {
    pub acquirer_config_map: Option<common_types::domain::AcquirerConfigBucket>,
    pub profile_id: common_utils::id_type::ProfileId,
}

impl From<ProfileAcquirerConfigs>
    for Option<api_models::profile_acquirer::ProfileAcquirerConfigsResponse>
{
    fn from(item: ProfileAcquirerConfigs) -> Self {
        item.acquirer_config_map.map(|config_map_val| {
            let default_id = config_map_val.default_acquirer_config.clone();

            let configs = config_map_val
                .configs
                .into_iter()
                .map(|(profile_acquirer_id, acquirer_configs)| {
                    (
                        profile_acquirer_id,
                        acquirer_configs
                            .iter()
                            .map(api_models::profile_acquirer::AcquirerBucketConfigResponse::from)
                            .collect(),
                    )
                })
                .collect();

            api_models::profile_acquirer::ProfileAcquirerConfigsResponse {
                default_acquirer_config: default_id,
                configs,
            }
        })
    }
}

impl ForeignFrom<diesel_models::organization::Organization> for OrganizationResponse {
    fn foreign_from(org: diesel_models::organization::Organization) -> Self {
        Self {
            #[cfg(feature = "v2")]
            id: org.get_organization_id(),

            #[cfg(feature = "v1")]
            organization_id: org.get_organization_id(),
            organization_name: org.get_organization_name(),
            organization_details: org.organization_details,
            metadata: org.metadata,
            modified_at: org.modified_at,
            created_at: org.created_at,
            organization_type: org.organization_type,
        }
    }
}

#[cfg(feature = "v1")]
impl ForeignTryFrom<domain::MerchantAccount> for MerchantAccountResponse {
    type Error = error_stack::Report<errors::ParsingError>;
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<MerchantAccountResponse as ForeignTryFrom<domain::MerchantAccount>>::foreign_try_from"))]
    fn foreign_try_from(item: domain::MerchantAccount) -> Result<Self, Self::Error> {
        let merchant_id = item.get_id().to_owned();
        let primary_business_details: Vec<api_models::admin::PrimaryBusinessDetails> = item
            .primary_business_details
            .parse_value("primary_business_details")?;

        let pm_collect_link_config: Option<api_models::admin::BusinessCollectLinkConfig> = item
            .pm_collect_link_config
            .map(|config| config.parse_value("pm_collect_link_config"))
            .transpose()?;

        let network_tokenization_credentials = item
            .network_tokenization_credentials
            .map(|headers| {
                headers
                    .into_inner()
                    .expose()
                    .parse_value("network_tokenization_credentials")
            })
            .transpose()?;

        Ok(Self {
            merchant_id,
            merchant_name: item.merchant_name,
            return_url: item.return_url,
            enable_payment_response_hash: item.enable_payment_response_hash,
            payment_response_hash_key: item.payment_response_hash_key.map(|key| {
                Secret::new(
                    key.peek()
                        .chars()
                        .take(consts::PAYMENT_RESPONSE_HASH_KEY_PREFIX_LEN)
                        .collect(),
                )
            }),
            redirect_to_merchant_with_http_post: item.redirect_to_merchant_with_http_post,
            merchant_details: item.merchant_details,
            webhook_details: item.webhook_details.clone().map(ForeignInto::foreign_into),
            routing_algorithm: item.routing_algorithm,
            sub_merchants_enabled: item.sub_merchants_enabled,
            parent_merchant_id: item.parent_merchant_id,
            publishable_key: Some(item.publishable_key),
            metadata: item.metadata,
            locker_id: item.locker_id,
            primary_business_details,
            frm_routing_algorithm: item.frm_routing_algorithm,
            #[cfg(feature = "payouts")]
            payout_routing_algorithm: item.payout_routing_algorithm,
            organization_id: item.organization_id,
            is_recon_enabled: item.is_recon_enabled,
            default_profile: item.default_profile,
            recon_status: item.recon_status,
            pm_collect_link_config,
            product_type: item.product_type,
            merchant_account_type: item.merchant_account_type,
            network_tokenization_credentials,
        })
    }
}

#[cfg(feature = "v2")]
impl ForeignTryFrom<domain::MerchantAccount> for MerchantAccountResponse {
    type Error = error_stack::Report<errors::ValidationError>;
    fn foreign_try_from(item: domain::MerchantAccount) -> Result<Self, Self::Error> {
        use common_utils::ext_traits::OptionExt;

        let id = item.get_id().to_owned();

        let merchant_name = item
            .merchant_name
            .get_required_value("merchant_name")?
            .into_inner();

        Ok(Self {
            id,
            merchant_name,
            merchant_details: item.merchant_details,
            publishable_key: item.publishable_key,
            metadata: item.metadata,
            organization_id: item.organization_id,
            recon_status: item.recon_status,
            product_type: item.product_type,
        })
    }
}
#[cfg(feature = "v1")]
impl ForeignTryFrom<domain::Profile> for ProfileResponse {
    type Error = error_stack::Report<errors::ParsingError>;

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<ProfileResponse as ForeignTryFrom<domain::Profile>>::foreign_try_from"))]
    fn foreign_try_from(item: domain::Profile) -> Result<Self, Self::Error> {
        let profile_id = item.get_id().to_owned();
        let outgoing_webhook_custom_http_headers = item
            .outgoing_webhook_custom_http_headers
            .map(|headers| {
                headers
                    .into_inner()
                    .expose()
                    .parse_value::<HashMap<String, Secret<String>>>(
                        "HashMap<String, Secret<String>>",
                    )
            })
            .transpose()?;

        let network_tokenization_credentials = item
            .network_tokenization_credentials
            .map(|headers| {
                headers
                    .into_inner()
                    .expose()
                    .parse_value("network_tokenization_credentials")
            })
            .transpose()?;

        let masked_outgoing_webhook_custom_http_headers =
            outgoing_webhook_custom_http_headers.map(MaskedHeaders::from_headers);

        let card_testing_guard_config = item
            .card_testing_guard_config
            .or(Some(CardTestingGuardConfig::default()));
        let (is_external_vault_enabled, external_vault_connector_details) =
            item.external_vault_details.into();

        Ok(Self {
            merchant_id: item.merchant_id,
            profile_id: profile_id.clone(),
            profile_name: item.profile_name,
            return_url: item.return_url,
            enable_payment_response_hash: item.enable_payment_response_hash,
            payment_response_hash_key: item.payment_response_hash_key.map(|key| {
                Secret::new(
                    key.peek()
                        .chars()
                        .take(consts::PAYMENT_RESPONSE_HASH_KEY_PREFIX_LEN)
                        .collect(),
                )
            }),
            redirect_to_merchant_with_http_post: item.redirect_to_merchant_with_http_post,
            webhook_details: item.webhook_details.map(ForeignInto::foreign_into),
            metadata: item.metadata,
            routing_algorithm: item.routing_algorithm,
            intent_fulfillment_time: item.intent_fulfillment_time,
            frm_routing_algorithm: item.frm_routing_algorithm,
            #[cfg(feature = "payouts")]
            payout_routing_algorithm: item.payout_routing_algorithm,
            applepay_verified_domains: item.applepay_verified_domains,
            payment_link_config: item.payment_link_config.map(ForeignInto::foreign_into),
            session_expiry: item.session_expiry,
            authentication_connector_details: item
                .authentication_connector_details
                .map(ForeignInto::foreign_into),
            payout_link_config: item.payout_link_config.map(ForeignInto::foreign_into),
            use_billing_as_payment_method_billing: item.use_billing_as_payment_method_billing,
            extended_card_info_config: item
                .extended_card_info_config
                .map(|config| config.expose().parse_value("ExtendedCardInfoConfig"))
                .transpose()?,
            collect_shipping_details_from_wallet_connector: item
                .collect_shipping_details_from_wallet_connector,
            collect_billing_details_from_wallet_connector: item
                .collect_billing_details_from_wallet_connector,
            always_collect_billing_details_from_wallet_connector: item
                .always_collect_billing_details_from_wallet_connector,
            always_collect_shipping_details_from_wallet_connector: item
                .always_collect_shipping_details_from_wallet_connector,
            is_connector_agnostic_mit_enabled: item.is_connector_agnostic_mit_enabled,
            outgoing_webhook_custom_http_headers: masked_outgoing_webhook_custom_http_headers,
            tax_connector_id: item.tax_connector_id,
            is_tax_connector_enabled: item.is_tax_connector_enabled,
            is_network_tokenization_enabled: item.is_network_tokenization_enabled,
            is_auto_retries_enabled: item.is_auto_retries_enabled,
            max_auto_retries_enabled: item.max_auto_retries_enabled,
            always_request_extended_authorization: item.always_request_extended_authorization,
            is_click_to_pay_enabled: item.is_click_to_pay_enabled,
            authentication_product_ids: item.authentication_product_ids,
            card_testing_guard_config: card_testing_guard_config.map(ForeignInto::foreign_into),
            is_clear_pan_retries_enabled: item.is_clear_pan_retries_enabled,
            force_3ds_challenge: item.force_3ds_challenge,
            is_debit_routing_enabled: Some(item.is_debit_routing_enabled),
            merchant_business_country: item.merchant_business_country,
            is_pre_network_tokenization_enabled: item.is_pre_network_tokenization_enabled,
            acquirer_configs: item.acquirer_config_map.clone().map(|config_map_val| {
                let mut configs = Vec::new();
                let default_config_id = config_map_val.default_acquirer_config;
                for (acquirer_id, config_list) in config_map_val.configs {
                    let is_default = default_config_id == Some(acquirer_id.clone());
                    for config in config_list {
                        configs.push(api_models::profile_acquirer::ProfileAcquirerResponse::from(
                            (acquirer_id.clone(), &profile_id, Some(&config), is_default),
                        ));
                    }
                }
                configs
            }),
            acquirer_config_bucket: ProfileAcquirerConfigs {
                acquirer_config_map: item.acquirer_config_map.clone(),
                profile_id: profile_id.clone(),
            }
            .into(),
            is_iframe_redirection_enabled: item.is_iframe_redirection_enabled,
            merchant_category_code: item.merchant_category_code,
            merchant_country_code: item.merchant_country_code,
            dispute_polling_interval: item.dispute_polling_interval,
            is_manual_retry_enabled: item.is_manual_retry_enabled,
            auto_fallback_capture_method: item
                .auto_fallback_capture_method
                .map(common_enums::AutoFallbackCaptureMethod::is_enabled),
            always_enable_overcapture: item.always_enable_overcapture,
            is_external_vault_enabled,
            external_vault_connector_details: external_vault_connector_details
                .map(ForeignFrom::foreign_from),
            billing_processor_id: item.billing_processor_id,
            is_l2_l3_enabled: Some(item.is_l2_l3_enabled),
            network_tokenization_credentials,
            payment_method_blocking: item.payment_method_blocking.map(ForeignInto::foreign_into),
            surcharge_connector_details: item
                .surcharge_connector_details
                .map(ForeignFrom::foreign_from),
        })
    }
}

#[cfg(feature = "v2")]
impl ForeignTryFrom<domain::Profile> for ProfileResponse {
    type Error = error_stack::Report<errors::ParsingError>;

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<ProfileResponse as ForeignTryFrom<domain::Profile>>::foreign_try_from"))]
    fn foreign_try_from(item: domain::Profile) -> Result<Self, Self::Error> {
        let id = item.get_id().to_owned();

        let outgoing_webhook_custom_http_headers = item
            .outgoing_webhook_custom_http_headers
            .map(|headers| {
                headers
                    .into_inner()
                    .expose()
                    .parse_value::<HashMap<String, Secret<String>>>(
                        "HashMap<String, Secret<String>>",
                    )
            })
            .transpose()?;

        let order_fulfillment_time = item
            .order_fulfillment_time
            .map(admin::OrderFulfillmentTime::try_new)
            .transpose()
            .change_context(errors::ParsingError::IntegerOverflow)?;
        let masked_outgoing_webhook_custom_http_headers =
            outgoing_webhook_custom_http_headers.map(MaskedHeaders::from_headers);

        let card_testing_guard_config = item
            .card_testing_guard_config
            .or(Some(CardTestingGuardConfig::default()));

        Ok(Self {
            merchant_id: item.merchant_id,
            id,
            profile_name: item.profile_name,
            return_url: item.return_url,
            enable_payment_response_hash: item.enable_payment_response_hash,
            payment_response_hash_key: item.payment_response_hash_key.map(|key| {
                Secret::new(
                    key.peek()
                        .chars()
                        .take(consts::PAYMENT_RESPONSE_HASH_KEY_PREFIX_LEN)
                        .collect(),
                )
            }),
            redirect_to_merchant_with_http_post: item.redirect_to_merchant_with_http_post,
            webhook_details: item.webhook_details.map(ForeignInto::foreign_into),
            metadata: item.metadata,
            applepay_verified_domains: item.applepay_verified_domains,
            payment_link_config: item.payment_link_config.map(ForeignInto::foreign_into),
            session_expiry: item.session_expiry,
            authentication_connector_details: item
                .authentication_connector_details
                .map(ForeignInto::foreign_into),
            payout_link_config: item.payout_link_config.map(ForeignInto::foreign_into),
            use_billing_as_payment_method_billing: item.use_billing_as_payment_method_billing,
            extended_card_info_config: item
                .extended_card_info_config
                .map(|config| config.expose().parse_value("ExtendedCardInfoConfig"))
                .transpose()?,
            collect_shipping_details_from_wallet_connector_if_required: item
                .collect_shipping_details_from_wallet_connector,
            collect_billing_details_from_wallet_connector_if_required: item
                .collect_billing_details_from_wallet_connector,
            always_collect_shipping_details_from_wallet_connector: item
                .always_collect_shipping_details_from_wallet_connector,
            always_collect_billing_details_from_wallet_connector: item
                .always_collect_billing_details_from_wallet_connector,
            is_connector_agnostic_mit_enabled: item.is_connector_agnostic_mit_enabled,
            outgoing_webhook_custom_http_headers: masked_outgoing_webhook_custom_http_headers,
            order_fulfillment_time,
            order_fulfillment_time_origin: item.order_fulfillment_time_origin,
            should_collect_cvv_during_payment: item.should_collect_cvv_during_payment,
            tax_connector_id: item.tax_connector_id,
            is_tax_connector_enabled: item.is_tax_connector_enabled,
            is_network_tokenization_enabled: item.is_network_tokenization_enabled,
            is_click_to_pay_enabled: item.is_click_to_pay_enabled,
            authentication_product_ids: item.authentication_product_ids,
            card_testing_guard_config: card_testing_guard_config.map(ForeignInto::foreign_into),
            is_clear_pan_retries_enabled: item.is_clear_pan_retries_enabled,
            is_debit_routing_enabled: Some(item.is_debit_routing_enabled),
            merchant_business_country: item.merchant_business_country,
            is_iframe_redirection_enabled: item.is_iframe_redirection_enabled,
            is_external_vault_enabled: item.is_external_vault_enabled,
            is_l2_l3_enabled: None,
            external_vault_connector_details: item
                .external_vault_connector_details
                .map(ForeignInto::foreign_into),
            merchant_category_code: item.merchant_category_code,
            merchant_country_code: item.merchant_country_code,
            split_txns_enabled: item.split_txns_enabled,
            revenue_recovery_trigger_model: item.revenue_recovery_trigger_model,
            revenue_recovery_retry_algorithm_type: item.revenue_recovery_retry_algorithm_type,
            billing_processor_id: item.billing_processor_id,
            surcharge_connector_details: item
                .surcharge_connector_details
                .map(ForeignInto::foreign_into),
            revenue_recovery_config: item.revenue_recovery_config.map(ForeignInto::foreign_into),
        })
    }
}

#[cfg(feature = "v1")]
#[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "create_profile_from_merchant_account", makes))]
pub async fn create_profile_from_merchant_account(
    state: &SessionState,
    merchant_account: domain::MerchantAccount,
    request: ProfileCreate,
    key_store: &MerchantKeyStore,
) -> Result<domain::Profile, error_stack::Report<errors::ApiErrorResponse>> {
    use common_utils::ext_traits::AsyncExt;
    use diesel_models::business_profile::CardTestingGuardConfig;

    use crate::core;

    // Generate a unique profile id
    let profile_id = common_utils::generate_profile_id_of_default_length();
    let merchant_id = merchant_account.get_id().to_owned();

    let current_time = common_utils::date_time::now();

    if let Some(url) = request
        .webhook_details
        .as_ref()
        .and_then(|details| details.webhook_url.as_ref())
        .map(|secret| secret.peek())
    {
        external_services::http_client::outbound_destination::validate_destination(
            url,
            state.conf.proxy.bypass_proxy_hosts.as_deref(),
        )
        .await
        .change_context(errors::ApiErrorResponse::InvalidRequestData {
            message: "webhook_url is not valid".to_string(),
        })?;
    }

    let webhook_details = request.webhook_details.map(ForeignInto::foreign_into);

    let payment_response_hash_key = request
        .payment_response_hash_key
        .or(merchant_account.payment_response_hash_key)
        .unwrap_or(Secret::new(
            common_utils::crypto::generate_cryptographically_secure_random_string(64),
        ));

    let payment_link_config = request.payment_link_config.map(ForeignInto::foreign_into);
    let key_manager_state = state.into();
    let outgoing_webhook_custom_http_headers = request
        .outgoing_webhook_custom_http_headers
        .async_map(|headers| {
            core::utils::create_encrypted_data(
                &key_manager_state,
                key_store,
                headers,
                common_utils::type_name!(diesel_models::payment_method::PaymentMethod),
            )
        })
        .await
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to encrypt outgoing webhook custom HTTP headers")?;

    let payout_link_config = request
        .payout_link_config
        .map(|payout_conf| match payout_conf.config.validate() {
            Ok(_) => Ok(payout_conf.foreign_into()),
            Err(e) => Err(error_stack::report!(
                errors::ApiErrorResponse::InvalidRequestData {
                    message: e.to_string()
                }
            )),
        })
        .transpose()?;

    let key = key_store.key.clone().into_inner();
    let key_manager_state = state.into();

    let card_testing_secret_key = Some(Secret::new(utils::generate_id(
        consts::FINGERPRINT_SECRET_LENGTH,
        "fs",
    )));

    let card_testing_guard_config = request
        .card_testing_guard_config
        .map(CardTestingGuardConfig::foreign_from)
        .or(Some(CardTestingGuardConfig::default()));

    Ok(domain::Profile::from(domain::ProfileSetter {
        profile_id,
        merchant_id,
        profile_name: request.profile_name.unwrap_or("default".to_string()),
        created_at: current_time,
        modified_at: current_time,
        return_url: request
            .return_url
            .map(|return_url| return_url.to_string())
            .or(merchant_account.return_url),
        enable_payment_response_hash: request
            .enable_payment_response_hash
            .unwrap_or(merchant_account.enable_payment_response_hash),
        payment_response_hash_key: Some(payment_response_hash_key),
        redirect_to_merchant_with_http_post: request
            .redirect_to_merchant_with_http_post
            .unwrap_or(merchant_account.redirect_to_merchant_with_http_post),
        webhook_details: webhook_details.or(merchant_account.webhook_details),
        metadata: request.metadata,
        routing_algorithm: None,
        intent_fulfillment_time: request
            .intent_fulfillment_time
            .map(i64::from)
            .or(merchant_account.intent_fulfillment_time)
            .or(Some(common_utils::consts::DEFAULT_INTENT_FULFILLMENT_TIME)),
        frm_routing_algorithm: request
            .frm_routing_algorithm
            .or(merchant_account.frm_routing_algorithm),
        #[cfg(feature = "payouts")]
        payout_routing_algorithm: request
            .payout_routing_algorithm
            .or(merchant_account.payout_routing_algorithm),
        #[cfg(not(feature = "payouts"))]
        payout_routing_algorithm: None,
        is_recon_enabled: merchant_account.is_recon_enabled,
        applepay_verified_domains: request.applepay_verified_domains,
        payment_link_config,
        session_expiry: request
            .session_expiry
            .map(i64::from)
            .or(Some(common_utils::consts::DEFAULT_SESSION_EXPIRY)),
        authentication_connector_details: request
            .authentication_connector_details
            .map(ForeignInto::foreign_into),
        payout_link_config,
        is_connector_agnostic_mit_enabled: request.is_connector_agnostic_mit_enabled,
        is_extended_card_info_enabled: None,
        extended_card_info_config: None,
        use_billing_as_payment_method_billing: request
            .use_billing_as_payment_method_billing
            .or(Some(true)),
        collect_shipping_details_from_wallet_connector: request
            .collect_shipping_details_from_wallet_connector
            .or(Some(false)),
        collect_billing_details_from_wallet_connector: request
            .collect_billing_details_from_wallet_connector
            .or(Some(false)),
        always_collect_billing_details_from_wallet_connector: request
            .always_collect_billing_details_from_wallet_connector
            .or(Some(false)),
        always_collect_shipping_details_from_wallet_connector: request
            .always_collect_shipping_details_from_wallet_connector
            .or(Some(false)),
        outgoing_webhook_custom_http_headers,
        tax_connector_id: request.tax_connector_id,
        is_tax_connector_enabled: request.is_tax_connector_enabled,
        dynamic_routing_algorithm: None,
        is_network_tokenization_enabled: request.is_network_tokenization_enabled,
        is_auto_retries_enabled: request.is_auto_retries_enabled.unwrap_or_default(),
        max_auto_retries_enabled: request.max_auto_retries_enabled.map(i16::from),
        always_request_extended_authorization: request.always_request_extended_authorization,
        is_click_to_pay_enabled: request.is_click_to_pay_enabled,
        authentication_product_ids: request.authentication_product_ids,
        card_testing_guard_config,
        card_testing_secret_key: card_testing_secret_key
            .async_lift(|inner| async {
                domain_types::crypto_operation(
                    &key_manager_state,
                    common_utils::type_name!(domain::Profile),
                    domain_types::CryptoOperation::EncryptOptional(inner),
                    km_types::Identifier::Merchant(key_store.merchant_id.clone()),
                    key.peek(),
                )
                .await
                .and_then(|val| val.try_into_optionaloperation())
            })
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("error while generating card testing secret key")?,
        is_clear_pan_retries_enabled: request.is_clear_pan_retries_enabled.unwrap_or_default(),
        force_3ds_challenge: request.force_3ds_challenge.unwrap_or_default(),
        is_debit_routing_enabled: request.is_debit_routing_enabled.unwrap_or_default(),
        merchant_business_country: request.merchant_business_country,
        is_iframe_redirection_enabled: request.is_iframe_redirection_enabled,
        is_pre_network_tokenization_enabled: request
            .is_pre_network_tokenization_enabled
            .unwrap_or_default(),
        merchant_category_code: request.merchant_category_code,
        merchant_country_code: request.merchant_country_code,
        dispute_polling_interval: request.dispute_polling_interval,
        is_manual_retry_enabled: request.is_manual_retry_enabled,
        auto_fallback_capture_method: request
            .auto_fallback_capture_method
            .map(common_enums::AutoFallbackCaptureMethod::from),
        always_enable_overcapture: request.always_enable_overcapture,
        external_vault_details: domain::ExternalVaultDetails::try_from((
            request.is_external_vault_enabled,
            request
                .external_vault_connector_details
                .map(ForeignInto::foreign_into),
        ))
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error while generating external_vault_details")?,
        billing_processor_id: request.billing_processor_id,
        is_l2_l3_enabled: request.is_l2_l3_enabled.unwrap_or(false),
        network_tokenization_credentials: None, // since credentials are at merchant level, they should not be in the profile, tracked in issue #15134
        payment_method_blocking: None,
        default_fallback_routing: None,
        surcharge_connector_details: request
            .surcharge_connector_details
            .map(ForeignInto::foreign_into),
    }))
}
