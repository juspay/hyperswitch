use std::str::FromStr;

#[cfg(feature = "v1")]
use api_models::admin::RevealWebhookUrl;
use api_models::{
    admin as admin_types, enums as api_enums, organization as org_types, routing as routing_types,
};
use common_enums::{MerchantAccountType, OrganizationType};
#[cfg(feature = "v1")]
use common_utils::ext_traits::ConfigExt;
use common_utils::{
    date_time,
    ext_traits::{AsyncExt, Encode, OptionExt, ValueExt},
    fp_utils, id_type, pii, type_name,
    types::keymanager::{self as km_types, KeyManagerState, ToEncryptable},
};
use diesel_models::payment_method;
#[cfg(all(any(feature = "v1", feature = "v2"), feature = "olap"))]
use diesel_models::{business_profile::CardTestingGuardConfig, organization::OrganizationBridge};
use error_stack::{report, FutureExt, ResultExt};
use external_services::http_client::{client, outbound_destination};
use hyperswitch_domain_models::{
    merchant_connector_account::{
        FromRequestEncryptableMerchantConnectorAccount, UpdateEncryptableMerchantConnectorAccount,
    },
    type_encryption::EncryptedJsonType,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
#[cfg(feature = "v1")]
use josekit::jwe;
use pm_auth::types as pm_auth_types;
use storage_impl::behaviour;
use untrusted_input::IntoUntrustedInner;
#[cfg(feature = "olap")]
use {
    base64::Engine,
    common_utils::{keymanager, types::keymanager::EncryptionTransferRequest},
};

use super::routing::helpers::redact_cgraph_cache;
#[cfg(feature = "v1")]
use crate::routes::webhooks::webhook_routes::{ConnectorWebhookRoute, MerchantConnectorWebhookUrl};
#[cfg(any(feature = "v1", feature = "v2"))]
use crate::types::transformers::ForeignFrom;
use crate::{
    consts,
    core::{
        connector_validation::ConnectorAuthTypeAndMetadataValidation,
        disputes,
        encryption::transfer_encryption_key,
        errors::{self, RouterResponse, RouterResult, StorageErrorExt},
        payment_methods::{cards, transformers, vault},
        payments::helpers,
        pm_auth::helpers::PaymentAuthConnectorDataExt,
        routing, utils as core_utils,
    },
    db::AccountsStorageInterface,
    logger,
    routes::{app::SessionStateInfo, metrics, SessionState},
    services::{self, api as service_api, authentication, pm_auth as payment_initiation_service},
    types::{
        self,
        api::{self, admin},
        domain::{
            self,
            types::{self as domain_types, AsyncLift},
        },
        storage::{self, enums::MerchantStorageScheme},
        transformers::{ForeignInto, ForeignTryFrom, ForeignTryInto},
    },
    utils,
};

// deja: the publishable key embeds a random UUIDv4 and is persisted on the
// merchant row + returned in the response, so it must replay to the recorded
// string for byte-exact self-replay.
#[inline]
#[cfg_attr(
    feature = "deja",
    deja::id(
        component = "router::admin",
        operation = "create_merchant_publishable_key",
        on_miss = {
            use common_utils::synth_shape::Synthesize as _;
            format!(
                "pk_{}_{}",
                router_env::env::prefix_for_env(),
                __deja_miss.uuid().simple()
            )
        },
        codec = SerdeCodec,
    )
)]
pub fn create_merchant_publishable_key() -> String {
    format!(
        "pk_{}_{}",
        router_env::env::prefix_for_env(),
        common_utils::generate_uuid_v4().simple()
    )
}

#[cfg(feature = "olap")]
fn add_publishable_key_to_decision_service(state: &SessionState, platform: &domain::Platform) {
    let state = state.clone();
    let publishable_key = platform
        .get_processor()
        .get_account()
        .publishable_key
        .clone();
    let merchant_id = platform.get_processor().get_account().get_id().clone();

    authentication::decision::spawn_tracked_job(
        async move {
            authentication::decision::add_publishable_key(
                &state,
                publishable_key.into(),
                merchant_id,
                None,
            )
            .await
        },
        authentication::decision::ADD,
    );
}

#[cfg(feature = "olap")]
pub async fn create_organization(
    state: SessionState,
    req: api::OrganizationCreateRequest,
) -> RouterResponse<api::OrganizationResponse> {
    let db_organization = ForeignFrom::foreign_from(req);
    state
        .accounts_store
        .insert_organization(db_organization)
        .await
        .to_duplicate_response(errors::ApiErrorResponse::GenericDuplicateError {
            message: "Organization with the given organization_name already exists".to_string(),
        })
        .attach_printable("Error when creating organization")
        .map(ForeignFrom::foreign_from)
        .map(service_api::ApplicationResponse::Json)
}

#[cfg(feature = "olap")]
pub async fn update_organization(
    state: SessionState,
    org_id: api::OrganizationId,
    req: api::OrganizationUpdateRequest,
) -> RouterResponse<api::OrganizationResponse> {
    let organization_update = diesel_models::organization::OrganizationUpdate::Update {
        organization_name: req.organization_name,
        organization_details: req.organization_details.into_untrusted_inner(),
        metadata: req.metadata.into_untrusted_inner(),
    };
    state
        .accounts_store
        .update_organization_by_org_id(&org_id.organization_id, organization_update)
        .await
        .to_not_found_response(errors::ApiErrorResponse::GenericNotFoundError {
            message: "organization with the given id does not exist".to_string(),
        })
        .attach_printable(format!(
            "Failed to update organization with organization_id: {:?}",
            org_id.organization_id
        ))
        .map(ForeignFrom::foreign_from)
        .map(service_api::ApplicationResponse::Json)
}

#[cfg(feature = "olap")]
pub async fn get_organization(
    state: SessionState,
    org_id: api::OrganizationId,
) -> RouterResponse<api::OrganizationResponse> {
    #[cfg(all(feature = "v1", feature = "olap"))]
    {
        CreateOrValidateOrganization::new(Some(org_id.organization_id), None)
            .create_or_validate(state.accounts_store.as_ref())
            .await
            .map(ForeignFrom::foreign_from)
            .map(service_api::ApplicationResponse::Json)
    }
    #[cfg(all(feature = "v2", feature = "olap"))]
    {
        CreateOrValidateOrganization::new(org_id.organization_id)
            .create_or_validate(state.accounts_store.as_ref())
            .await
            .map(ForeignFrom::foreign_from)
            .map(service_api::ApplicationResponse::Json)
    }
}

#[cfg(all(feature = "olap", feature = "v1"))]
fn create_platform_merchant_account_request(
    merchant_id: id_type::MerchantId,
    merchant_name: String,
    organization_id: id_type::OrganizationId,
) -> admin_types::MerchantAccountCreate {
    admin_types::MerchantAccountCreate {
        merchant_id,
        merchant_name: Some(Secret::new(merchant_name)),
        organization_id: Some(organization_id),
        merchant_account_type: Some(MerchantAccountType::Platform),
        merchant_details: None,
        return_url: None,
        webhook_details: None,
        sub_merchants_enabled: None,
        parent_merchant_id: None,
        enable_payment_response_hash: None,
        payment_response_hash_key: None,
        redirect_to_merchant_with_http_post: None,
        publishable_key: None,
        locker_id: None,
        metadata: None,
        routing_algorithm: None,
        primary_business_details: None,
        frm_routing_algorithm: None,
        #[cfg(feature = "payouts")]
        payout_routing_algorithm: None,
        pm_collect_link_config: None,
        product_type: Some(consts::user::DEFAULT_PRODUCT_TYPE),
        network_tokenization_credentials: None,
    }
}

#[cfg(all(feature = "olap", feature = "v1"))]
pub async fn convert_organization_to_platform_organization(
    state: SessionState,
    org_id: api::OrganizationId,
    req: org_types::ConvertOrganizationToPlatformRequest,
) -> RouterResponse<org_types::ConvertOrganizationToPlatformResponse> {
    // Validate platform feature is enabled
    fp_utils::when(!state.conf().platform.enabled, || {
        Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "Platform feature is not enabled".to_string()
        }))
    })?;

    let organization = state
        .accounts_store
        .find_organization_by_org_id(&org_id.organization_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::GenericNotFoundError {
            message: "Organization with the given id does not exist".to_string(),
        })?;

    // Validate organization is not already of type Platform
    fp_utils::when(
        organization.get_organization_type() == OrganizationType::Platform,
        || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: format!(
                    "Organization is already of type {:?}",
                    OrganizationType::Platform
                ),
            }))
        },
    )?;

    // Validate organization doesn't already have a platform_merchant_id
    fp_utils::when(organization.platform_merchant_id.is_some(), || {
        Err(report!(errors::ApiErrorResponse::InternalServerError))
    })?;

    state
        .accounts_store
        .update_organization_by_org_id(
            &org_id.organization_id,
            diesel_models::organization::OrganizationUpdate::ConvertToPlatform,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to update organization type to Platform")?;

    let platform_merchant_name = req
        .platform_merchant_name
        .map(|merchant_name| merchant_name.peek().to_string())
        .unwrap_or_else(|| {
            format!(
                "{} Platform",
                organization.get_organization_name().unwrap_or_default()
            )
        });

    let platform_merchant_id =
        utils::user::generate_env_specific_merchant_id(platform_merchant_name.clone())
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "Invalid platform merchant name".to_string(),
            })?;

    let merchant_create_request = create_platform_merchant_account_request(
        platform_merchant_id.clone(),
        platform_merchant_name.clone(),
        org_id.organization_id.clone(),
    );

    Box::pin(create_merchant_account(
        state.clone(),
        merchant_create_request,
        Some(authentication::AuthenticationDataWithOrg {
            organization_id: org_id.organization_id.clone(),
        }),
    ))
    .await?;

    let updated_organization = state
        .accounts_store
        .update_organization_by_org_id(
            &org_id.organization_id,
            diesel_models::organization::OrganizationUpdate::UpdatePlatformMerchant {
                platform_merchant_id: platform_merchant_id.clone(),
            },
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to update organization type to Platform")?;

    Ok(service_api::ApplicationResponse::Json(
        org_types::ConvertOrganizationToPlatformResponse {
            organization_id: updated_organization.get_organization_id(),
            organization_type: updated_organization.get_organization_type(),
            platform_merchant_id,
        },
    ))
}

#[cfg(feature = "olap")]
pub async fn create_merchant_account(
    state: SessionState,
    req: api::MerchantAccountCreate,
    org_data_from_auth: Option<authentication::AuthenticationDataWithOrg>,
) -> RouterResponse<api::MerchantAccountResponse> {
    #[cfg(feature = "v1")]
    req.network_tokenization_credentials
        .as_ref()
        .map(validate_network_tokenization_credentials_format)
        .transpose()?;

    let db = state.store.as_ref();
    let key = services::generate_aes256_key()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to generate aes 256 key")?;

    let master_key = db.get_master_key();

    let key_manager_state: &KeyManagerState = &(&state).into();
    let merchant_id = req.get_merchant_reference_id();

    if state.conf.locker.locker_enabled && state.conf.locker.create_entity_on_merchant_create {
        vault::create_entity_in_locker(&state, &merchant_id)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to create entity in locker for merchant")?;
    }

    let identifier = km_types::Identifier::Merchant(merchant_id.clone());
    keymanager::transfer_key_to_key_manager(
        key_manager_state,
        EncryptionTransferRequest {
            identifier: identifier.clone(),
            key: hyperswitch_masking::StrongSecret::new(consts::BASE64_ENGINE.encode(key)),
        },
    )
    .await
    .change_context(errors::ApiErrorResponse::DuplicateMerchantAccount)
    .attach_printable("Failed to insert key to KeyManager")?;

    let key_store = domain::MerchantKeyStore {
        merchant_id: merchant_id.clone(),
        key: domain_types::crypto_operation(
            key_manager_state,
            type_name!(domain::MerchantKeyStore),
            domain_types::CryptoOperation::EncryptLocally(key.to_vec().into()),
            identifier.clone(),
            master_key,
        )
        .await
        .and_then(|val| val.try_into_operation())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to decrypt data from key store")?,
        created_at: date_time::now(),
    };

    let domain_merchant_account = req
        .create_domain_model_from_request(
            &state,
            key_store.clone(),
            &merchant_id,
            org_data_from_auth,
        )
        .await?;

    let key_store_master_key = master_key.to_vec().into();
    state
        .accounts_store
        .insert_merchant_key_store(key_store.clone(), &key_store_master_key)
        .await
        .to_duplicate_response(errors::ApiErrorResponse::DuplicateMerchantAccount)?;

    let merchant_account = state
        .accounts_store
        .insert_merchant(domain_merchant_account, &key_store)
        .await
        .to_duplicate_response(errors::ApiErrorResponse::DuplicateMerchantAccount)?;

    if merchant_account.is_platform_account() {
        state
            .accounts_store
            .update_organization_by_org_id(
                &merchant_account.organization_id,
                diesel_models::organization::OrganizationUpdate::UpdatePlatformMerchant {
                    platform_merchant_id: merchant_id.clone(),
                },
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update organization with platform_merchant_id")?;
    }

    let platform = domain::Platform::new(
        merchant_account.clone(),
        key_store.clone(),
        merchant_account.clone(),
        key_store.clone(),
        None,
    );

    add_publishable_key_to_decision_service(&state, &platform);

    Ok(service_api::ApplicationResponse::Json(
        api::MerchantAccountResponse::foreign_try_from(merchant_account)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed while generating response")?,
    ))
}

#[cfg(feature = "olap")]
#[async_trait::async_trait]
trait MerchantAccountCreateBridge {
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key: domain::MerchantKeyStore,
        identifier: &id_type::MerchantId,
        org_data_from_auth: Option<authentication::AuthenticationDataWithOrg>,
    ) -> RouterResult<domain::MerchantAccount>;
}

#[cfg(all(feature = "v1", feature = "olap"))]
#[async_trait::async_trait]
impl MerchantAccountCreateBridge for api::MerchantAccountCreate {
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key_store: domain::MerchantKeyStore,
        identifier: &id_type::MerchantId,
        org_data_from_auth: Option<authentication::AuthenticationDataWithOrg>,
    ) -> RouterResult<domain::MerchantAccount> {
        let publishable_key = create_merchant_publishable_key();

        let primary_business_details = self.get_primary_details_as_value().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "primary_business_details".into(),
            },
        )?;

        if let Some(url) = self
            .webhook_details
            .as_ref()
            .and_then(|details| details.webhook_url.as_ref())
            .map(|secret| secret.peek())
        {
            outbound_destination::validate_destination(
                url,
                state.conf.proxy.bypass_proxy_hosts.as_deref(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "webhook_url is not valid".to_string(),
            })?;
        }

        let webhook_details = self.webhook_details.clone().map(ForeignInto::foreign_into);

        let pm_collect_link_config = self.get_pm_link_config_as_value().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "pm_collect_link_config".into(),
            },
        )?;

        let merchant_details = self.get_merchant_details_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "merchant_details".into(),
            },
        )?;

        self.parse_routing_algorithm()
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "routing_algorithm".into(),
            })
            .attach_printable("Invalid routing algorithm given")?;

        let metadata = self.get_metadata_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "metadata".into(),
            },
        )?;

        // Get the enable payment response hash as a boolean, where the default value is true
        let enable_payment_response_hash = self.get_enable_payment_response_hash();

        let payment_response_hash_key = self.get_payment_response_hash_key();

        let parent_merchant_id = get_parent_merchant(
            state,
            self.sub_merchants_enabled,
            self.parent_merchant_id.as_ref(),
            &key_store,
        )
        .await?;

        let org_id = match (&self.organization_id, &org_data_from_auth) {
            (Some(req_org_id), Some(auth)) => {
                if req_org_id != &auth.organization_id {
                    return Err(errors::ApiErrorResponse::InvalidRequestData {
                        message: "Mismatched organization_id in request and authenticated context"
                            .to_string(),
                    }
                    .into());
                }
                Some(req_org_id.clone())
            }
            (None, Some(auth)) => Some(auth.organization_id.clone()),
            (req_org_id, _) => req_org_id.clone(),
        };

        let requested_account_type = self.merchant_account_type;
        let organization = CreateOrValidateOrganization::new(org_id, requested_account_type)
            .create_or_validate(state.accounts_store.as_ref())
            .await?;

        let merchant_account_type = match organization.get_organization_type() {
            OrganizationType::Standard => match self.merchant_account_type.unwrap_or_default() {
                MerchantAccountType::Standard => MerchantAccountType::Standard,
                MerchantAccountType::Connected => {
                    return Err(errors::ApiErrorResponse::InvalidRequestData {
                        message:
                            "Merchant account type must be Standard for a Standard Organization"
                                .to_string(),
                    }
                    .into());
                }
                MerchantAccountType::Platform => {
                    return Err(errors::ApiErrorResponse::InvalidRequestData {
                        message:
                            "Merchant account type cannot be Platform for a Standard Organization"
                                .to_string(),
                    }
                    .into());
                }
            },

            OrganizationType::Platform => {
                if organization.platform_merchant_id.is_none() {
                    // First merchant in a Platform org must be Platform
                    MerchantAccountType::Platform
                } else {
                    match self.merchant_account_type.unwrap_or_default() {
                        MerchantAccountType::Standard => MerchantAccountType::Standard,
                        MerchantAccountType::Connected => {
                            if state.conf.platform.allow_connected_merchants {
                                MerchantAccountType::Connected
                            } else {
                                return Err(errors::ApiErrorResponse::InvalidRequestData {
                                    message: "Connected merchant accounts are not allowed"
                                        .to_string(),
                                }
                                .into());
                            }
                        }
                        MerchantAccountType::Platform => {
                            return Err(errors::ApiErrorResponse::InvalidRequestData {
                                message:
                                    "Only one Platform merchant account is allowed per Organization"
                                        .to_string(),
                            }
                            .into());
                        }
                    }
                }
            }
        };

        self.network_tokenization_credentials
            .as_ref()
            .map(|credentials| {
                validate_network_tokenization_credentials_for_merchant_account_type(
                    credentials,
                    merchant_account_type,
                )
            })
            .transpose()?;

        let key = key_store.key.clone().into_inner();
        let key_manager_state = state.into();

        let network_tokenization_credentials = self
            .network_tokenization_credentials
            .async_map(|value| cards::create_encrypted_data(&key_manager_state, &key_store, value))
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt network_tokenization_credentials")?;

        let merchant_account = async {
            Ok::<_, error_stack::Report<common_utils::errors::CryptoError>>(
                domain::MerchantAccountSetter {
                    merchant_id: identifier.clone(),
                    merchant_name: self
                        .merchant_name
                        .async_lift(|inner| async {
                            domain_types::crypto_operation(
                                &key_manager_state,
                                type_name!(domain::MerchantAccount),
                                domain_types::CryptoOperation::EncryptOptional(inner),
                                km_types::Identifier::Merchant(key_store.merchant_id.clone()),
                                key.peek(),
                            )
                            .await
                            .and_then(|val| val.try_into_optionaloperation())
                        })
                        .await?,
                    merchant_details: merchant_details
                        .async_lift(|inner| async {
                            domain_types::crypto_operation(
                                &key_manager_state,
                                type_name!(domain::MerchantAccount),
                                domain_types::CryptoOperation::EncryptOptional(inner),
                                km_types::Identifier::Merchant(key_store.merchant_id.clone()),
                                key.peek(),
                            )
                            .await
                            .and_then(|val| val.try_into_optionaloperation())
                        })
                        .await?,
                    return_url: self.return_url.map(|a| a.to_string()),
                    webhook_details,
                    routing_algorithm: Some(serde_json::json!({
                        "algorithm_id": null,
                        "timestamp": 0
                    })),
                    sub_merchants_enabled: self.sub_merchants_enabled,
                    parent_merchant_id,
                    enable_payment_response_hash,
                    payment_response_hash_key,
                    redirect_to_merchant_with_http_post: self
                        .redirect_to_merchant_with_http_post
                        .unwrap_or_default(),
                    publishable_key,
                    locker_id: self.locker_id,
                    metadata,
                    storage_scheme: MerchantStorageScheme::PostgresOnly,
                    primary_business_details,
                    created_at: date_time::now(),
                    modified_at: date_time::now(),
                    intent_fulfillment_time: None,
                    frm_routing_algorithm: self.frm_routing_algorithm,
                    #[cfg(feature = "payouts")]
                    payout_routing_algorithm: self.payout_routing_algorithm,
                    #[cfg(not(feature = "payouts"))]
                    payout_routing_algorithm: None,
                    organization_id: organization.get_organization_id(),
                    is_recon_enabled: false,
                    default_profile: None,
                    recon_status: diesel_models::enums::ReconStatus::NotRequested,
                    payment_link_config: None,
                    pm_collect_link_config,
                    version: common_types::consts::API_VERSION,
                    is_platform_account: false,
                    product_type: self.product_type,
                    merchant_account_type,
                    network_tokenization_credentials,
                    fingerprint_secret: Some(Secret::new(utils::generate_id(
                        consts::FINGERPRINT_SECRET_LENGTH,
                        "fs",
                    ))),
                    offer_engine_config: None,
                    apple_pay_certificates: None,
                    apple_pay_certificates_encrypted: None,
                    google_pay_decryption_config: None,
                    google_pay_decryption_config_encrypted: None,
                    ip_restriction: None,
                    agentic_payments_config: None,
                },
            )
        }
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

        let mut domain_merchant_account = domain::MerchantAccount::from(merchant_account);

        Box::pin(
            CreateProfile::new(self.primary_business_details.clone()).create_profiles(
                state,
                &mut domain_merchant_account,
                &key_store,
            ),
        )
        .await?;

        Ok(domain_merchant_account)
    }
}

#[cfg(feature = "olap")]
enum CreateOrValidateOrganization {
    /// Creates a new organization
    #[cfg(feature = "v1")]
    Create {
        merchant_account_type: Option<MerchantAccountType>,
    },
    /// Validates if this organization exists in the records
    Validate {
        organization_id: id_type::OrganizationId,
    },
}

#[cfg(feature = "olap")]
impl CreateOrValidateOrganization {
    #[cfg(all(feature = "v1", feature = "olap"))]
    /// Create an action to either create or validate the given organization_id
    /// If organization_id is passed, then validate if this organization exists
    /// If not passed, create a new organization
    fn new(
        organization_id: Option<id_type::OrganizationId>,
        merchant_account_type: Option<MerchantAccountType>,
    ) -> Self {
        if let Some(organization_id) = organization_id {
            Self::Validate { organization_id }
        } else {
            Self::Create {
                merchant_account_type,
            }
        }
    }

    #[cfg(all(feature = "v2", feature = "olap"))]
    /// Create an action to validate the provided organization_id
    fn new(organization_id: id_type::OrganizationId) -> Self {
        Self::Validate { organization_id }
    }

    #[cfg(feature = "olap")]
    /// Apply the action, whether to create the organization or validate the given organization_id
    async fn create_or_validate(
        &self,
        db: &dyn AccountsStorageInterface,
    ) -> RouterResult<diesel_models::organization::Organization> {
        match self {
            #[cfg(feature = "v1")]
            Self::Create {
                merchant_account_type,
            } => {
                let org_type = match merchant_account_type {
                    Some(MerchantAccountType::Platform) => OrganizationType::Platform,
                    Some(MerchantAccountType::Connected) => {
                        return Err(errors::ApiErrorResponse::InvalidRequestData {
                            message: "Organization cannot be created with connected merchant only"
                                .to_string(),
                        }
                        .into());
                    }
                    Some(MerchantAccountType::Standard) | None => OrganizationType::Standard,
                };
                let new_organization =
                    api_models::organization::OrganizationNew::new(org_type, None);
                let db_organization = ForeignFrom::foreign_from(new_organization);
                db.insert_organization(db_organization)
                    .await
                    .to_duplicate_response(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Error when creating organization")
            }
            Self::Validate { organization_id } => db
                .find_organization_by_org_id(organization_id)
                .await
                .to_not_found_response(errors::ApiErrorResponse::GenericNotFoundError {
                    message: "organization with the given id does not exist".to_string(),
                }),
        }
    }
}

#[cfg(all(feature = "v1", feature = "olap"))]
enum CreateProfile {
    /// Create profiles from primary business details
    /// If there is only one profile created, then set this profile as default
    CreateFromPrimaryBusinessDetails {
        primary_business_details: Vec<admin_types::PrimaryBusinessDetails>,
    },
    /// Create a default profile, set this as default profile
    CreateDefaultProfile,
}

#[cfg(all(feature = "v1", feature = "olap"))]
impl CreateProfile {
    /// Create a new profile action from the given information
    /// If primary business details exist, then create profiles from them
    /// If primary business details are empty, then create default profile
    fn new(primary_business_details: Option<Vec<admin_types::PrimaryBusinessDetails>>) -> Self {
        match primary_business_details {
            Some(primary_business_details) if !primary_business_details.is_empty() => {
                Self::CreateFromPrimaryBusinessDetails {
                    primary_business_details,
                }
            }
            _ => Self::CreateDefaultProfile,
        }
    }

    async fn create_profiles(
        &self,
        state: &SessionState,
        merchant_account: &mut domain::MerchantAccount,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<()> {
        match self {
            Self::CreateFromPrimaryBusinessDetails {
                primary_business_details,
            } => {
                let business_profiles = Box::pin(Self::create_profiles_for_each_business_details(
                    state,
                    merchant_account.clone(),
                    primary_business_details,
                    key_store,
                ))
                .await?;

                // Update the default business profile in merchant account
                if business_profiles.len() == 1 {
                    merchant_account.default_profile = business_profiles
                        .first()
                        .map(|business_profile| business_profile.get_id().to_owned())
                }
            }
            Self::CreateDefaultProfile => {
                let business_profile = Box::pin(self.create_default_business_profile(
                    state,
                    merchant_account.clone(),
                    key_store,
                ))
                .await?;

                merchant_account.default_profile = Some(business_profile.get_id().to_owned());
            }
        }

        Ok(())
    }

    /// Create default profile
    async fn create_default_business_profile(
        &self,
        state: &SessionState,
        merchant_account: domain::MerchantAccount,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<domain::Profile> {
        let business_profile = Box::pin(create_and_insert_business_profile(
            state,
            api_models::admin::ProfileCreate::default(),
            merchant_account.clone(),
            key_store,
        ))
        .await?;

        Ok(business_profile)
    }

    /// Create profile for each primary_business_details,
    /// If there is no default profile in merchant account and only one primary_business_detail
    /// is available, then create a default profile.
    async fn create_profiles_for_each_business_details(
        state: &SessionState,
        merchant_account: domain::MerchantAccount,
        primary_business_details: &Vec<admin_types::PrimaryBusinessDetails>,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<Vec<domain::Profile>> {
        let mut business_profiles_vector = Vec::with_capacity(primary_business_details.len());

        // This must ideally be run in a transaction,
        // if there is an error in inserting some profile, because of unique constraints
        // the whole query must be rolled back
        for business_profile in primary_business_details {
            let profile_name =
                format!("{}_{}", business_profile.country, business_profile.business);

            let profile_create_request = api_models::admin::ProfileCreate {
                profile_name: Some(profile_name),
                ..Default::default()
            };

            Box::pin(create_and_insert_business_profile(
                state,
                profile_create_request,
                merchant_account.clone(),
                key_store,
            ))
            .await
            .map_err(|profile_insert_error| {
                logger::warn!("Profile already exists {profile_insert_error:?}");
            })
            .map(|business_profile| business_profiles_vector.push(business_profile))
            .ok();
        }

        Ok(business_profiles_vector)
    }
}

#[cfg(all(feature = "v2", feature = "olap"))]
#[async_trait::async_trait]
impl MerchantAccountCreateBridge for api::MerchantAccountCreate {
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key_store: domain::MerchantKeyStore,
        identifier: &id_type::MerchantId,
        _org_data: Option<authentication::AuthenticationDataWithOrg>,
    ) -> RouterResult<domain::MerchantAccount> {
        let publishable_key = create_merchant_publishable_key();

        let metadata = self.get_metadata_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "metadata".into(),
            },
        )?;

        let merchant_details = self.get_merchant_details_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "merchant_details".into(),
            },
        )?;

        let organization_id = self.organization_id.clone();
        let organization = CreateOrValidateOrganization::new(organization_id)
            .create_or_validate(state.accounts_store.as_ref())
            .await?;

        // V2 currently supports creation of Standard merchant accounts only, irrespective of organization type
        let merchant_account_type = MerchantAccountType::Standard;

        let key = key_store.key.into_inner();
        let id = identifier.to_owned();
        let key_manager_state = state.into();
        let identifier = km_types::Identifier::Merchant(id.clone());

        async {
            Ok::<_, error_stack::Report<common_utils::errors::CryptoError>>(
                domain::MerchantAccount::from(domain::MerchantAccountSetter {
                    id,
                    merchant_name: Some(
                        domain_types::crypto_operation(
                            &key_manager_state,
                            type_name!(domain::MerchantAccount),
                            domain_types::CryptoOperation::Encrypt(
                                self.merchant_name
                                    .map(|merchant_name| merchant_name.into_inner()),
                            ),
                            identifier.clone(),
                            key.peek(),
                        )
                        .await
                        .and_then(|val| val.try_into_operation())?,
                    ),
                    merchant_details: merchant_details
                        .async_lift(|inner| async {
                            domain_types::crypto_operation(
                                &key_manager_state,
                                type_name!(domain::MerchantAccount),
                                domain_types::CryptoOperation::EncryptOptional(inner),
                                identifier.clone(),
                                key.peek(),
                            )
                            .await
                            .and_then(|val| val.try_into_optionaloperation())
                        })
                        .await?,
                    publishable_key,
                    metadata,
                    storage_scheme: MerchantStorageScheme::PostgresOnly,
                    created_at: date_time::now(),
                    modified_at: date_time::now(),
                    organization_id: organization.get_organization_id(),
                    recon_status: diesel_models::enums::ReconStatus::NotRequested,
                    is_platform_account: false,
                    version: common_types::consts::API_VERSION,
                    product_type: self.product_type,
                    merchant_account_type,
                    network_tokenization_credentials: None,
                    fingerprint_secret: Some(Secret::new(utils::generate_id(
                        consts::FINGERPRINT_SECRET_LENGTH,
                        "fs",
                    ))),
                    apple_pay_certificates: None,
                    apple_pay_certificates_encrypted: None,
                    google_pay_decryption_config: None,
                    google_pay_decryption_config_encrypted: None,
                    ip_restriction: None,
                    agentic_payments_config: None,
                }),
            )
        }
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("failed to encrypt merchant details")
    }
}

#[cfg(all(feature = "olap", feature = "v2"))]
pub async fn list_merchant_account(
    state: SessionState,
    organization_id: api_models::organization::OrganizationId,
) -> RouterResponse<Vec<api::MerchantAccountResponse>> {
    let merchant_accounts = state
        .accounts_store
        .list_merchant_accounts_by_organization_id(&organization_id.organization_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let merchant_accounts = merchant_accounts
        .into_iter()
        .map(|merchant_account| {
            api::MerchantAccountResponse::foreign_try_from(merchant_account).change_context(
                errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "merchant_account".into(),
                },
            )
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(services::ApplicationResponse::Json(merchant_accounts))
}

#[cfg(all(feature = "olap", feature = "v1"))]
pub async fn list_merchant_account(
    state: SessionState,
    req: api_models::admin::MerchantAccountListRequest,
    org_data_from_auth: Option<authentication::AuthenticationDataWithOrg>,
) -> RouterResponse<Vec<api::MerchantAccountResponse>> {
    if let Some(auth) = org_data_from_auth {
        if auth.organization_id != req.organization_id {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Organization ID in request and authentication do not match".to_string(),
            }
            .into());
        }
    }
    let merchant_accounts = state
        .accounts_store
        .list_merchant_accounts_by_organization_id(&req.organization_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let merchant_accounts = merchant_accounts
        .into_iter()
        .map(|merchant_account| {
            api::MerchantAccountResponse::foreign_try_from(merchant_account).change_context(
                errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "merchant_account".into(),
                },
            )
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(services::ApplicationResponse::Json(merchant_accounts))
}

pub async fn get_merchant_account(
    state: SessionState,
    req: api::MerchantId,
    _profile_id: Option<id_type::ProfileId>,
) -> RouterResponse<api::MerchantAccountResponse> {
    let db = state.store.as_ref();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&req.merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&req.merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    Ok(service_api::ApplicationResponse::Json(
        api::MerchantAccountResponse::foreign_try_from(merchant_account)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to construct response")?,
    ))
}

#[cfg(feature = "v1")]
/// For backwards compatibility, whenever new business labels are passed in
/// primary_business_details, create a profile
pub async fn create_profile_from_business_labels(
    state: &SessionState,
    key_store: &domain::MerchantKeyStore,
    merchant_id: &id_type::MerchantId,
    new_business_details: Vec<admin_types::PrimaryBusinessDetails>,
) -> RouterResult<()> {
    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(merchant_id, key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let old_business_details = merchant_account
        .primary_business_details
        .clone()
        .parse_value::<Vec<admin_types::PrimaryBusinessDetails>>("PrimaryBusinessDetails")
        .change_context(errors::ApiErrorResponse::InvalidDataValue {
            field_name: "routing_algorithm".into(),
        })
        .attach_printable("Invalid routing algorithm given")?;

    // find the diff between two vectors
    let business_profiles_to_create = new_business_details
        .into_iter()
        .filter(|business_details| !old_business_details.contains(business_details))
        .collect::<Vec<_>>();

    for business_profile in business_profiles_to_create {
        let profile_name = format!("{}_{}", business_profile.country, business_profile.business);

        let profile_create_request = admin_types::ProfileCreate {
            profile_name: Some(profile_name),
            ..Default::default()
        };

        let profile_create_result = Box::pin(create_and_insert_business_profile(
            state,
            profile_create_request,
            merchant_account.clone(),
            key_store,
        ))
        .await
        .map_err(|profile_insert_error| {
            // If there is any duplicate error, we need not take any action
            logger::warn!("Profile already exists {profile_insert_error:?}");
        });

        // If a profile is created, then unset the default profile
        if profile_create_result.is_ok() && merchant_account.default_profile.is_some() {
            let unset_default_profile = domain::MerchantAccountUpdate::UnsetDefaultProfile;
            state
                .accounts_store
                .update_merchant(merchant_account.clone(), unset_default_profile, key_store)
                .await
                .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        }
    }

    Ok(())
}

#[cfg(any(feature = "v1", feature = "v2", feature = "olap"))]
#[async_trait::async_trait]
trait MerchantAccountUpdateBridge {
    async fn get_update_merchant_object(
        self,
        state: &SessionState,
        merchant_id: &id_type::MerchantId,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<storage::MerchantAccountUpdate>;
}

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl MerchantAccountUpdateBridge for api::MerchantAccountUpdate {
    async fn get_update_merchant_object(
        self,
        state: &SessionState,
        merchant_id: &id_type::MerchantId,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<storage::MerchantAccountUpdate> {
        let key_manager_state = &state.into();
        let key = key_store.key.get_inner().peek();

        let primary_business_details = self.get_primary_details_as_value().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "primary_business_details".into(),
            },
        )?;

        let pm_collect_link_config = self.get_pm_link_config_as_value().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "pm_collect_link_config".into(),
            },
        )?;

        let merchant_details = self.get_merchant_details_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "merchant_details".into(),
            },
        )?;

        self.parse_routing_algorithm().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "routing_algorithm".into(),
            },
        )?;

        if let Some(credentials) = self.network_tokenization_credentials.as_ref() {
            validate_network_tokenization_credentials_format(credentials)?;

            let merchant_account = state
                .accounts_store
                .find_merchant_account_by_merchant_id(merchant_id, key_store)
                .await
                .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
            validate_network_tokenization_credentials_for_merchant_account_type(
                credentials,
                merchant_account.merchant_account_type,
            )?;
        }

        if let Some(url) = self
            .webhook_details
            .as_ref()
            .and_then(|details| details.webhook_url.as_ref())
            .map(|secret| secret.peek())
        {
            outbound_destination::validate_destination(
                url,
                state.conf.proxy.bypass_proxy_hosts.as_deref(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "webhook_url is not valid".to_string(),
            })?;
        }

        let webhook_details = self.webhook_details.map(ForeignInto::foreign_into);

        let parent_merchant_id = get_parent_merchant(
            state,
            self.sub_merchants_enabled,
            self.parent_merchant_id.as_ref(),
            key_store,
        )
        .await?;

        // This supports changing the business profile by passing in the profile_id
        let business_profile_id_update = if let Some(ref profile_id) = self.default_profile {
            let merchant_account = state
                .accounts_store
                .find_merchant_account_by_merchant_id(merchant_id, key_store)
                .await
                .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

            let platform = domain::Platform::new(
                merchant_account.clone(),
                key_store.clone(),
                merchant_account,
                key_store.clone(),
                None,
            );

            // Validate whether profile_id passed in request is valid and is linked to the merchant
            core_utils::validate_and_get_business_profile(
                state.accounts_store.as_ref(),
                platform.get_processor(),
                Some(profile_id),
            )
            .await?
            .map(|business_profile| Some(business_profile.get_id().to_owned()))
        } else {
            None
        };

        #[cfg(any(feature = "v1", feature = "v2"))]
        // In order to support backwards compatibility, if a business_labels are passed in the update
        // call, then create new profiles with the profile_name as business_label
        self.primary_business_details
            .clone()
            .async_map(|primary_business_details| async {
                let _ = Box::pin(create_profile_from_business_labels(
                    state,
                    key_store,
                    merchant_id,
                    primary_business_details,
                ))
                .await;
            })
            .await;

        let network_tokenization_credentials = self
            .network_tokenization_credentials
            .async_map(|value| cards::create_encrypted_data(key_manager_state, key_store, value))
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt network_tokenization_credentials")?;

        let offer_engine_config = self
            .offer_engine_config
            .async_map(|value| {
                core_utils::create_encrypted_data(
                    key_manager_state,
                    key_store,
                    value,
                    type_name!(storage::MerchantAccount),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt offer_engine_config")?;

        let agentic_payments_config = self
            .agentic_payments_config
            .async_map(|value| {
                core_utils::create_encrypted_data(
                    key_manager_state,
                    key_store,
                    value,
                    type_name!(storage::MerchantAccount),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt agentic_payments_config")?;

        let identifier = km_types::Identifier::Merchant(key_store.merchant_id.clone());
        Ok(storage::MerchantAccountUpdate::Update {
            merchant_name: self
                .merchant_name
                .map(Secret::new)
                .async_lift(|inner| async {
                    domain_types::crypto_operation(
                        key_manager_state,
                        type_name!(storage::MerchantAccount),
                        domain_types::CryptoOperation::EncryptOptional(inner),
                        identifier.clone(),
                        key,
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt merchant name")?,
            merchant_details: merchant_details
                .async_lift(|inner| async {
                    domain_types::crypto_operation(
                        key_manager_state,
                        type_name!(storage::MerchantAccount),
                        domain_types::CryptoOperation::EncryptOptional(inner),
                        identifier.clone(),
                        key,
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt merchant details")?,
            return_url: self.return_url.map(|a| a.to_string()),
            webhook_details,
            sub_merchants_enabled: self.sub_merchants_enabled,
            parent_merchant_id,
            enable_payment_response_hash: self.enable_payment_response_hash,
            payment_response_hash_key: self.payment_response_hash_key,
            redirect_to_merchant_with_http_post: self.redirect_to_merchant_with_http_post,
            locker_id: self.locker_id,
            metadata: self.metadata.into_untrusted_inner(),
            publishable_key: None,
            primary_business_details,
            frm_routing_algorithm: self.frm_routing_algorithm,
            intent_fulfillment_time: None,
            #[cfg(feature = "payouts")]
            payout_routing_algorithm: self.payout_routing_algorithm,
            #[cfg(not(feature = "payouts"))]
            payout_routing_algorithm: None,
            default_profile: business_profile_id_update,
            payment_link_config: None,
            pm_collect_link_config,
            routing_algorithm: self.routing_algorithm,
            network_tokenization_credentials,
            offer_engine_config,
            agentic_payments_config,
        })
    }
}

#[cfg(feature = "v2")]
#[async_trait::async_trait]
impl MerchantAccountUpdateBridge for api::MerchantAccountUpdate {
    async fn get_update_merchant_object(
        self,
        state: &SessionState,
        _merchant_id: &id_type::MerchantId,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<storage::MerchantAccountUpdate> {
        let key_manager_state = &state.into();
        let key = key_store.key.get_inner().peek();

        let merchant_details = self.get_merchant_details_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "merchant_details".into(),
            },
        )?;

        let metadata = self.get_metadata_as_secret().change_context(
            errors::ApiErrorResponse::InvalidDataValue {
                field_name: "metadata".into(),
            },
        )?;

        let identifier = km_types::Identifier::Merchant(key_store.merchant_id.clone());
        Ok(storage::MerchantAccountUpdate::Update {
            merchant_name: self
                .merchant_name
                .map(Secret::new)
                .async_lift(|inner| async {
                    domain_types::crypto_operation(
                        key_manager_state,
                        type_name!(storage::MerchantAccount),
                        domain_types::CryptoOperation::EncryptOptional(inner),
                        identifier.clone(),
                        key,
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt merchant name")?,
            merchant_details: merchant_details
                .async_lift(|inner| async {
                    domain_types::crypto_operation(
                        key_manager_state,
                        type_name!(storage::MerchantAccount),
                        domain_types::CryptoOperation::EncryptOptional(inner),
                        identifier.clone(),
                        key,
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt merchant details")?,
            metadata: metadata.map(Box::new),
            publishable_key: None,
        })
    }
}

pub async fn merchant_account_update(
    state: SessionState,
    merchant_id: &id_type::MerchantId,
    _profile_id: Option<id_type::ProfileId>,
    req: api::MerchantAccountUpdate,
) -> RouterResponse<api::MerchantAccountResponse> {
    let db = state.store.as_ref();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let merchant_account_storage_object = req
        .get_update_merchant_object(&state, merchant_id, &key_store)
        .await
        .attach_printable("Failed to create merchant account update object")?;

    let response = state
        .accounts_store
        .update_specific_fields_in_merchant(
            merchant_id,
            merchant_account_storage_object,
            &key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    Ok(service_api::ApplicationResponse::Json(
        api::MerchantAccountResponse::foreign_try_from(response)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed while generating response")?,
    ))
}

pub async fn merchant_account_delete(
    state: SessionState,
    merchant_id: id_type::MerchantId,
) -> RouterResponse<api::MerchantAccountDeleteResponse> {
    let mut is_deleted = false;
    let db = state.store.as_ref();
    let key_store_master_key = state.store.get_master_key().to_vec().into();
    let merchant_key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &merchant_key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    fp_utils::when(merchant_account.is_platform_account(), || {
        Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "Platform merchant account cannot be deleted".to_string(),
        }))
    })?;

    let is_merchant_account_deleted = state
        .accounts_store
        .delete_merchant_account_by_merchant_id(&merchant_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    if is_merchant_account_deleted {
        let is_merchant_key_store_deleted = state
            .accounts_store
            .delete_merchant_key_store_by_merchant_id(&merchant_id)
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        is_deleted = is_merchant_account_deleted && is_merchant_key_store_deleted;
    }

    let state = state.clone();
    authentication::decision::spawn_tracked_job(
        async move {
            authentication::decision::revoke_api_key(
                &state,
                merchant_account.publishable_key.into(),
            )
            .await
        },
        authentication::decision::REVOKE,
    );

    match db
        .delete_config_by_key(merchant_id.get_requires_cvv_key().as_str())
        .await
    {
        Ok(_) => Ok::<_, errors::ApiErrorResponse>(()),
        Err(err) => {
            if err.current_context().is_db_not_found() {
                logger::error!("requires_cvv config not found in db: {err:?}");
                Ok(())
            } else {
                Err(err
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed while deleting requires_cvv config"))?
            }
        }
    }
    .ok();

    let response = api::MerchantAccountDeleteResponse {
        merchant_id,
        deleted: is_deleted,
    };
    Ok(service_api::ApplicationResponse::Json(response))
}

#[cfg(feature = "v1")]
async fn get_parent_merchant(
    state: &SessionState,
    sub_merchants_enabled: Option<bool>,
    parent_merchant: Option<&id_type::MerchantId>,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<Option<id_type::MerchantId>> {
    Ok(match sub_merchants_enabled {
        Some(true) => {
            Some(
                parent_merchant.ok_or_else(|| {
                    report!(errors::ValidationError::MissingRequiredField {
                        field_name: "parent_merchant_id".into()
                    })
                    .change_context(errors::ApiErrorResponse::PreconditionFailed {
                        message: "If `sub_merchants_enabled` is `true`, then `parent_merchant_id` is mandatory".to_string(),
                    })
                })
                .map(|id| validate_merchant_id(state, id,key_store).change_context(
                    errors::ApiErrorResponse::InvalidDataValue { field_name: "parent_merchant_id".into() }
                ))?
                .await?
                .get_id().to_owned()
            )
        }
        _ => None,
    })
}

#[cfg(feature = "v1")]
async fn validate_merchant_id(
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<domain::MerchantAccount> {
    state
        .accounts_store
        .find_merchant_account_by_merchant_id(merchant_id, key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
}

struct ConnectorStatusAndDisabledValidation<'a> {
    status: &'a Option<api_enums::ConnectorStatus>,
    disabled: &'a Option<bool>,
    auth: &'a types::ConnectorAuthType,
    current_status: &'a api_enums::ConnectorStatus,
}

impl ConnectorStatusAndDisabledValidation<'_> {
    fn validate_status_and_disabled(
        &self,
    ) -> RouterResult<(api_enums::ConnectorStatus, Option<bool>)> {
        let connector_status = match (self.status, self.auth) {
            (
                Some(common_enums::ConnectorStatus::Active),
                types::ConnectorAuthType::TemporaryAuth,
            ) => {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Connector status cannot be active when using TemporaryAuth"
                        .to_string(),
                }
                .into());
            }
            (Some(status), _) => status,
            (None, types::ConnectorAuthType::TemporaryAuth) => {
                &common_enums::ConnectorStatus::Inactive
            }
            (None, _) => self.current_status,
        };

        let disabled = match (self.disabled, connector_status) {
            (Some(false), common_enums::ConnectorStatus::Inactive) => {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Connector cannot be enabled when connector_status is inactive or when using TemporaryAuth"
                        .to_string(),
                }
                .into());
            }
            (Some(disabled), _) => Some(*disabled),
            (None, common_enums::ConnectorStatus::Inactive) => Some(true),
            // Enable the connector if nothing is passed in the request
            (None, _) => Some(false),
        };

        Ok((*connector_status, disabled))
    }
}

struct ConnectorMetadata<'a> {
    connector_metadata: &'a Option<pii::SecretSerdeValue>,
}

impl ConnectorMetadata<'_> {
    fn validate_apple_pay_certificates_in_mca_metadata(&self) -> RouterResult<()> {
        self.connector_metadata
            .clone()
            .map(api_models::payments::ConnectorMetadata::from_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidDataFormat {
                field_name: "metadata".into(),
                expected_format: "connector metadata".to_string(),
            })?
            .and_then(|metadata| metadata.get_apple_pay_certificates())
            .map(|(certificate, certificate_key)| {
                client::create_identity_from_certificate_and_key(certificate, certificate_key)
            })
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "certificate/certificate key".into(),
            })?;
        Ok(())
    }
}

struct PMAuthConfigValidation<'a> {
    connector_type: &'a api_enums::ConnectorType,
    pm_auth_config: &'a Option<pii::SecretSerdeValue>,
    state: &'a SessionState,
    merchant_id: &'a id_type::MerchantId,
    profile_id: &'a id_type::ProfileId,
}

impl PMAuthConfigValidation<'_> {
    async fn validate_pm_auth(&self, val: &pii::SecretSerdeValue) -> RouterResponse<()> {
        let config = serde_json::from_value::<api_models::pm_auth::PaymentMethodAuthConfig>(
            val.clone().expose(),
        )
        .change_context(errors::ApiErrorResponse::InvalidRequestData {
            message: "invalid data received for payment method auth config".to_string(),
        })
        .attach_printable("Failed to deserialize Payment Method Auth config")?;

        // Fetching disabled MCAs too: PM auth config may reference MCAs that are
        // temporarily disabled — validation checks existence, not activity.
        let all_mcas = self.state.accounts_store.list_merchant_connector_accounts_without_encrypted_including_disabled_by_merchant_id_profile_id(
                    self.merchant_id,
                    self.profile_id,
                )
            .await
            .change_context(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                id: self.merchant_id.get_string_repr().to_owned(),
            })?;
        for conn_choice in config.enabled_payment_methods {
            all_mcas
                .iter()
                .find(|mca| mca.get_id() == conn_choice.mca_id)
                .ok_or(errors::ApiErrorResponse::GenericNotFoundError {
                    message: "payment method auth connector account not found".to_string(),
                })?;
        }

        Ok(services::ApplicationResponse::StatusOk)
    }

    async fn validate_pm_auth_config(&self) -> RouterResult<()> {
        if self.connector_type != &api_enums::ConnectorType::PaymentMethodAuth {
            if let Some(val) = self.pm_auth_config.clone() {
                self.validate_pm_auth(&val).await?;
            }
        }
        Ok(())
    }
}

struct ConnectorTypeAndConnectorName<'a> {
    connector_type: &'a api_enums::ConnectorType,
    connector_name: &'a api_enums::Connector,
}

impl ConnectorTypeAndConnectorName<'_> {
    fn get_routable_connector(&self) -> RouterResult<Option<api_enums::RoutableConnectors>> {
        let mut routable_connector =
            api_enums::RoutableConnectors::from_str(&self.connector_name.to_string()).ok();

        let vault_connector =
            api_enums::convert_vault_connector(self.connector_name.to_string().as_str());
        let pm_auth_connector =
            api_enums::convert_pm_auth_connector(self.connector_name.to_string().as_str());
        let authentication_connector =
            api_enums::convert_authentication_connector(self.connector_name.to_string().as_str());
        let tax_connector =
            api_enums::convert_tax_connector(self.connector_name.to_string().as_str());
        let billing_connector =
            api_enums::convert_billing_connector(self.connector_name.to_string().as_str());
        let surcharge_connector =
            api_enums::convert_surcharge_connector(self.connector_name.to_string().as_str());

        if pm_auth_connector.is_some() {
            if self.connector_type != &api_enums::ConnectorType::PaymentMethodAuth
                && self.connector_type != &api_enums::ConnectorType::PaymentProcessor
            {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector type given".to_string(),
                }
                .into());
            }
        } else if authentication_connector.is_some() {
            if self.connector_type != &api_enums::ConnectorType::AuthenticationProcessor {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector type given".to_string(),
                }
                .into());
            }
        } else if tax_connector.is_some() {
            if self.connector_type != &api_enums::ConnectorType::TaxProcessor {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector type given".to_string(),
                }
                .into());
            }
        } else if billing_connector.is_some() {
            if self.connector_type != &api_enums::ConnectorType::BillingProcessor {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector type given".to_string(),
                }
                .into());
            }
        } else if vault_connector.is_some() {
            if self.connector_type != &api_enums::ConnectorType::VaultProcessor {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector type given".to_string(),
                }
                .into());
            }
        } else if surcharge_connector.is_some() {
            if self.connector_type != &api_enums::ConnectorType::SurchargeProcessor {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector type given".to_string(),
                }
                .into());
            }
        } else {
            let routable_connector_option = self
                .connector_name
                .to_string()
                .parse::<api_enums::RoutableConnectors>()
                .change_context(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Invalid connector name given".to_string(),
                })?;
            routable_connector = Some(routable_connector_option);
        };
        Ok(routable_connector)
    }
}
#[cfg(feature = "v1")]
struct MerchantDefaultConfigUpdate<'a> {
    routable_connector: &'a Option<api_enums::RoutableConnectors>,
    merchant_connector_id: &'a id_type::MerchantConnectorAccountId,
    state: &'a SessionState,
    merchant_id: &'a id_type::MerchantId,
    profile_id: &'a id_type::ProfileId,
    transaction_type: &'a api_enums::TransactionType,
    business_profile: &'a domain::Profile,
    key_store: &'a domain::MerchantKeyStore,
}
#[cfg(feature = "v1")]
impl MerchantDefaultConfigUpdate<'_> {
    async fn retrieve_and_update_default_fallback_routing_algorithm_if_routable_connector_exists(
        &self,
    ) -> RouterResult<()> {
        let mut default_routing_config = routing::helpers::get_merchant_default_config(
            self.state.store.as_ref(),
            self.merchant_id.get_string_repr(),
            self.transaction_type,
        )
        .await?;

        let mut default_routing_config_for_profile = routing::helpers::get_merchant_default_config(
            self.state.store.as_ref(),
            self.profile_id.get_string_repr(),
            self.transaction_type,
        )
        .await?;

        if let Some(routable_connector_val) = self.routable_connector {
            let choice = routing_types::RoutableConnectorChoice {
                choice_kind: routing_types::RoutableChoiceKind::FullStruct,
                connector: *routable_connector_val,
                merchant_connector_id: Some(self.merchant_connector_id.clone()),
            };
            if !default_routing_config.contains(&choice) {
                default_routing_config.push(choice.clone());
                routing::helpers::update_merchant_default_config(
                    self.state.store.as_ref(),
                    self.merchant_id.get_string_repr(),
                    default_routing_config.clone(),
                    self.transaction_type,
                )
                .await?;
            }
            if !default_routing_config_for_profile.contains(&choice.clone()) {
                default_routing_config_for_profile.push(choice.clone());
                routing::helpers::update_merchant_default_config(
                    self.state.store.as_ref(),
                    self.profile_id.get_string_repr(),
                    default_routing_config_for_profile.clone(),
                    self.transaction_type,
                )
                .await?;
            }
            // Update the business_profile.default_fallback_routing column
            let mut profile_fallback_config = if let Some(default_fallback_routing) =
                &self.business_profile.default_fallback_routing
            {
                default_fallback_routing
                    .clone()
                    .expose()
                    .parse_value::<Vec<routing_types::RoutableConnectorChoice>>(
                        "Vec<RoutableConnectorChoice>",
                    )
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Business Profile default config has invalid structure")?
            } else {
                Vec::new()
            };
            if !profile_fallback_config.contains(&choice) {
                profile_fallback_config.push(choice);
                let default_fallback_routing = Secret::from(
                    profile_fallback_config
                        .encode_to_value()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to convert routing ref to value")?,
                );
                let profile_update = domain::ProfileUpdate::DefaultRoutingFallbackUpdate {
                    default_fallback_routing: Some(default_fallback_routing),
                };
                self.state
                    .accounts_store
                    .update_profile_by_profile_id(
                        self.key_store,
                        self.business_profile.clone(),
                        profile_update,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "Failed to update routing algorithm ref in business profile",
                    )?;
            }
        }
        Ok(())
    }

    async fn retrieve_and_delete_from_default_fallback_routing_algorithm_if_routable_connector_exists(
        &self,
    ) -> RouterResult<()> {
        let mut default_routing_config = routing::helpers::get_merchant_default_config(
            self.state.store.as_ref(),
            self.merchant_id.get_string_repr(),
            self.transaction_type,
        )
        .await?;

        let mut default_routing_config_for_profile = routing::helpers::get_merchant_default_config(
            self.state.store.as_ref(),
            self.profile_id.get_string_repr(),
            self.transaction_type,
        )
        .await?;

        if let Some(routable_connector_val) = self.routable_connector {
            let choice = routing_types::RoutableConnectorChoice {
                choice_kind: routing_types::RoutableChoiceKind::FullStruct,
                connector: *routable_connector_val,
                merchant_connector_id: Some(self.merchant_connector_id.clone()),
            };
            if default_routing_config.contains(&choice) {
                default_routing_config.retain(|mca| {
                    mca.merchant_connector_id.as_ref() != Some(self.merchant_connector_id)
                });
                routing::helpers::update_merchant_default_config(
                    self.state.store.as_ref(),
                    self.merchant_id.get_string_repr(),
                    default_routing_config.clone(),
                    self.transaction_type,
                )
                .await?;
            }
            if default_routing_config_for_profile.contains(&choice.clone()) {
                default_routing_config_for_profile.retain(|mca| {
                    mca.merchant_connector_id.as_ref() != Some(self.merchant_connector_id)
                });
                routing::helpers::update_merchant_default_config(
                    self.state.store.as_ref(),
                    self.profile_id.get_string_repr(),
                    default_routing_config_for_profile.clone(),
                    self.transaction_type,
                )
                .await?;
            }
            // Update the business_profile.default_fallback_routing column
            let mut profile_fallback_config = if let Some(default_fallback_routing) =
                &self.business_profile.default_fallback_routing
            {
                default_fallback_routing
                    .clone()
                    .expose()
                    .parse_value::<Vec<routing_types::RoutableConnectorChoice>>(
                        "Vec<RoutableConnectorChoice>",
                    )
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Business Profile default config has invalid structure")?
            } else {
                Vec::new()
            };
            if profile_fallback_config.contains(&choice) {
                profile_fallback_config.retain(|mca| {
                    mca.merchant_connector_id.as_ref() != Some(self.merchant_connector_id)
                });
                let default_fallback_routing = Secret::from(
                    profile_fallback_config
                        .encode_to_value()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to convert routing ref to value")?,
                );
                let profile_update = domain::ProfileUpdate::DefaultRoutingFallbackUpdate {
                    default_fallback_routing: Some(default_fallback_routing),
                };
                self.state
                    .accounts_store
                    .update_profile_by_profile_id(
                        self.key_store,
                        self.business_profile.clone(),
                        profile_update,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "Failed to update routing algorithm ref in business profile",
                    )?;
            }
        }
        Ok(())
    }
}
#[cfg(feature = "v2")]
struct DefaultFallbackRoutingConfigUpdate<'a> {
    routable_connector: &'a Option<api_enums::RoutableConnectors>,
    merchant_connector_id: &'a id_type::MerchantConnectorAccountId,
    state: &'a SessionState,
    business_profile: domain::Profile,
    key_store: hyperswitch_domain_models::merchant_key_store::MerchantKeyStore,
    key_manager_state: &'a KeyManagerState,
}
#[cfg(feature = "v2")]
impl DefaultFallbackRoutingConfigUpdate<'_> {
    async fn retrieve_and_update_default_fallback_routing_algorithm_if_routable_connector_exists(
        &self,
    ) -> RouterResult<()> {
        let profile_wrapper = ProfileWrapper::new(self.business_profile.clone());
        let default_routing_config_for_profile =
            &mut profile_wrapper.get_default_fallback_list_of_connector_under_profile()?;
        if let Some(routable_connector_val) = self.routable_connector {
            let choice = routing_types::RoutableConnectorChoice {
                choice_kind: routing_types::RoutableChoiceKind::FullStruct,
                connector: *routable_connector_val,
                merchant_connector_id: Some(self.merchant_connector_id.clone()),
            };
            if !default_routing_config_for_profile.contains(&choice.clone()) {
                default_routing_config_for_profile.push(choice);

                profile_wrapper
                    .update_default_fallback_routing_of_connectors_under_profile(
                        self.state.accounts_store.as_ref(),
                        default_routing_config_for_profile,
                        self.key_manager_state,
                        &self.key_store,
                    )
                    .await?
            }
        }
        Ok(())
    }

    async fn retrieve_and_delete_from_default_fallback_routing_algorithm_if_routable_connector_exists(
        &self,
    ) -> RouterResult<()> {
        let profile_wrapper = ProfileWrapper::new(self.business_profile.clone());
        let default_routing_config_for_profile =
            &mut profile_wrapper.get_default_fallback_list_of_connector_under_profile()?;
        if let Some(routable_connector_val) = self.routable_connector {
            let choice = routing_types::RoutableConnectorChoice {
                choice_kind: routing_types::RoutableChoiceKind::FullStruct,
                connector: *routable_connector_val,
                merchant_connector_id: Some(self.merchant_connector_id.clone()),
            };
            if default_routing_config_for_profile.contains(&choice.clone()) {
                default_routing_config_for_profile.retain(|mca| {
                    mca.merchant_connector_id.as_ref() != Some(self.merchant_connector_id)
                });

                profile_wrapper
                    .update_default_fallback_routing_of_connectors_under_profile(
                        self.state.accounts_store.as_ref(),
                        default_routing_config_for_profile,
                        self.key_manager_state,
                        &self.key_store,
                    )
                    .await?
            }
        }
        Ok(())
    }
}
#[cfg(any(feature = "v1", feature = "v2", feature = "olap"))]
#[async_trait::async_trait]
trait MerchantConnectorAccountUpdateBridge {
    async fn get_merchant_connector_account_from_id(
        self,
        db: &dyn AccountsStorageInterface,
        merchant_id: &id_type::MerchantId,
        merchant_connector_id: &id_type::MerchantConnectorAccountId,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<domain::MerchantConnectorAccount>;

    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        mca: &domain::MerchantConnectorAccount,
        key_manager_state: &KeyManagerState,
        platform: &domain::Platform,
    ) -> RouterResult<domain::MerchantConnectorAccountUpdate>;
}

#[cfg(all(feature = "v2", feature = "olap"))]
#[async_trait::async_trait]
impl MerchantConnectorAccountUpdateBridge for api_models::admin::MerchantConnectorUpdate {
    async fn get_merchant_connector_account_from_id(
        self,
        db: &dyn AccountsStorageInterface,
        _merchant_id: &id_type::MerchantId,
        merchant_connector_id: &id_type::MerchantConnectorAccountId,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<domain::MerchantConnectorAccount> {
        db.find_merchant_connector_account_by_id(merchant_connector_id, key_store)
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
    }

    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        mca: &domain::MerchantConnectorAccount,
        key_manager_state: &KeyManagerState,
        platform: &domain::Platform,
    ) -> RouterResult<domain::MerchantConnectorAccountUpdate> {
        let frm_configs = self.get_frm_config_as_secret();

        let payment_methods_enabled = self.payment_methods_enabled;

        let auth = types::ConnectorAuthType::from_secret_value(
            self.connector_account_details
                .clone()
                .unwrap_or(mca.connector_account_details.clone().into_inner()),
        )
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "connector_account_details".into(),
            expected_format: "auth_type and api_key".to_string(),
        })?;

        let metadata = self
            .metadata
            .clone()
            .into_untrusted_inner()
            .or(mca.metadata.clone());

        let connector_auth_type_and_metadata_validation = ConnectorAuthTypeAndMetadataValidation {
            connector_name: &mca.connector_name,
            auth_type: &auth,
            connector_meta_data: &metadata,
        };

        connector_auth_type_and_metadata_validation.validate_auth_and_metadata_type()?;
        let connector_status_and_disabled_validation = ConnectorStatusAndDisabledValidation {
            status: &self.status,
            disabled: &self.disabled,
            auth: &auth,
            current_status: &mca.status,
        };

        let (connector_status, disabled) =
            connector_status_and_disabled_validation.validate_status_and_disabled()?;

        let pm_auth_config_validation = PMAuthConfigValidation {
            connector_type: &self.connector_type,
            pm_auth_config: &self.pm_auth_config,
            state,
            merchant_id: platform.get_processor().get_account().get_id(),
            profile_id: &mca.profile_id.clone(),
        };

        pm_auth_config_validation.validate_pm_auth_config().await?;

        let merchant_recipient_data = if let Some(data) = &self.additional_merchant_data {
            Some(
                process_open_banking_connectors(
                    state,
                    platform.get_processor().get_account().get_id(),
                    &auth,
                    &self.connector_type,
                    &mca.connector_name,
                    types::AdditionalMerchantData::foreign_from(data.clone()),
                    platform.get_processor().get_key_store(),
                )
                .await?,
            )
        } else {
            None
        }
        .map(|data| {
            serde_json::to_value(types::AdditionalMerchantData::OpenBankingRecipientData(
                data,
            ))
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize MerchantRecipientData")?;

        let encrypted_data = domain_types::crypto_operation(
            key_manager_state,
            type_name!(domain::MerchantConnectorAccount),
            domain_types::CryptoOperation::BatchEncrypt(
                UpdateEncryptableMerchantConnectorAccount::to_encryptable(
                    UpdateEncryptableMerchantConnectorAccount {
                        connector_account_details: self.connector_account_details,
                        connector_wallets_details:
                            helpers::get_connector_wallets_details_with_apple_pay_certificates(
                                &self.metadata.clone().into_untrusted_inner(),
                                &self.connector_wallets_details,
                            )
                            .await?,
                        additional_merchant_data: merchant_recipient_data.map(Secret::new),
                    },
                ),
            ),
            km_types::Identifier::Merchant(
                platform.get_processor().get_key_store().merchant_id.clone(),
            ),
            platform.get_processor().get_key_store().key.peek(),
        )
        .await
        .and_then(|val| val.try_into_batchoperation())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while decrypting connector account details".to_string())?;

        let encrypted_data =
            UpdateEncryptableMerchantConnectorAccount::from_encryptable(encrypted_data)
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed while decrypting connector account details")?;

        let feature_metadata = self
            .feature_metadata
            .as_ref()
            .map(ForeignTryFrom::foreign_try_from)
            .transpose()?;

        Ok(storage::MerchantConnectorAccountUpdate::Update {
            connector_type: Some(self.connector_type),
            connector_label: self.connector_label.clone(),
            connector_account_details: Box::new(encrypted_data.connector_account_details),
            disabled,
            payment_methods_enabled,
            metadata: self.metadata.into_untrusted_inner(),
            frm_configs,
            connector_webhook_details: match &self.connector_webhook_details {
                Some(connector_webhook_details) => Box::new(
                    connector_webhook_details
                        .encode_to_value()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .map(Some)?
                        .map(Secret::new),
                ),
                None => Box::new(None),
            },
            applepay_verified_domains: None,
            pm_auth_config: Box::new(self.pm_auth_config),
            status: Some(connector_status),
            additional_merchant_data: Box::new(encrypted_data.additional_merchant_data),
            connector_wallets_details: Box::new(encrypted_data.connector_wallets_details),
            feature_metadata: Box::new(feature_metadata),
        })
    }
}

#[cfg(all(feature = "v1", feature = "olap"))]
#[async_trait::async_trait]
impl MerchantConnectorAccountUpdateBridge for api_models::admin::MerchantConnectorUpdate {
    async fn get_merchant_connector_account_from_id(
        self,
        db: &dyn AccountsStorageInterface,
        merchant_id: &id_type::MerchantId,
        merchant_connector_id: &id_type::MerchantConnectorAccountId,
        key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<domain::MerchantConnectorAccount> {
        db.find_by_merchant_connector_account_merchant_id_merchant_connector_id(
            merchant_id,
            merchant_connector_id,
            key_store,
        )
        .await
        .to_not_found_response(
            errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                id: merchant_connector_id.get_string_repr().to_string(),
            },
        )
    }

    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        mca: &domain::MerchantConnectorAccount,
        key_manager_state: &KeyManagerState,
        platform: &domain::Platform,
    ) -> RouterResult<domain::MerchantConnectorAccountUpdate> {
        let payment_methods_enabled = self.payment_methods_enabled.map(|pm_enabled| {
            pm_enabled
                .iter()
                .flat_map(Encode::encode_to_value)
                .map(Secret::new)
                .collect::<Vec<pii::SecretSerdeValue>>()
        });

        let frm_configs = get_frm_config_as_secret(self.frm_configs);

        let auth: types::ConnectorAuthType = self
            .connector_account_details
            .clone()
            .unwrap_or(mca.connector_account_details.clone().into_inner())
            .parse_value("ConnectorAuthType")
            .change_context(errors::ApiErrorResponse::InvalidDataFormat {
                field_name: "connector_account_details".into(),
                expected_format: "auth_type and api_key".to_string(),
            })?;
        let metadata = self
            .metadata
            .clone()
            .into_untrusted_inner()
            .or(mca.metadata.clone());

        let connector_name = mca.connector_name.as_ref();
        let connector_enum = api_models::enums::Connector::from_str(connector_name)
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "connector".into(),
            })
            .attach_printable_lazy(|| {
                format!("unable to parse connector name {connector_name:?}")
            })?;
        let connector_auth_type_and_metadata_validation = ConnectorAuthTypeAndMetadataValidation {
            connector_name: &connector_enum,
            auth_type: &auth,
            connector_meta_data: &metadata,
        };
        connector_auth_type_and_metadata_validation.validate_auth_and_metadata_type()?;
        let connector_status_and_disabled_validation = ConnectorStatusAndDisabledValidation {
            status: &self.status,
            disabled: &self.disabled,
            auth: &auth,
            current_status: &mca.status,
        };
        let (connector_status, disabled) =
            connector_status_and_disabled_validation.validate_status_and_disabled()?;

        if self.connector_type != api_enums::ConnectorType::PaymentMethodAuth {
            if let Some(val) = self.pm_auth_config.clone() {
                validate_pm_auth(
                    val,
                    state,
                    platform.get_processor().get_account().get_id(),
                    platform.clone(),
                    &mca.profile_id,
                )
                .await?;
            }
        }

        let merchant_recipient_data = if let Some(data) = &self.additional_merchant_data {
            Some(
                process_open_banking_connectors(
                    state,
                    platform.get_processor().get_account().get_id(),
                    &auth,
                    &self.connector_type,
                    &connector_enum,
                    types::AdditionalMerchantData::foreign_from(data.clone()),
                    platform.get_processor().get_key_store(),
                )
                .await?,
            )
        } else {
            None
        }
        .map(|data| {
            serde_json::to_value(types::AdditionalMerchantData::OpenBankingRecipientData(
                data,
            ))
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize MerchantRecipientData")?;

        let encrypted_data = domain_types::crypto_operation(
            key_manager_state,
            type_name!(domain::MerchantConnectorAccount),
            domain_types::CryptoOperation::BatchEncrypt(
                UpdateEncryptableMerchantConnectorAccount::to_encryptable(
                    UpdateEncryptableMerchantConnectorAccount {
                        connector_account_details: self.connector_account_details,
                        connector_wallets_details:
                            helpers::get_connector_wallets_details_with_apple_pay_certificates(
                                &self.metadata.clone().into_untrusted_inner(),
                                &self.connector_wallets_details,
                            )
                            .await?,
                        additional_merchant_data: merchant_recipient_data.map(Secret::new),
                        apple_pay_certificates_encrypted: None,
                        webhook_token: None,
                    },
                ),
            ),
            km_types::Identifier::Merchant(
                platform.get_processor().get_key_store().merchant_id.clone(),
            ),
            platform.get_processor().get_key_store().key.peek(),
        )
        .await
        .and_then(|val| val.try_into_batchoperation())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while decrypting connector account details".to_string())?;

        let encrypted_data =
            UpdateEncryptableMerchantConnectorAccount::from_encryptable(encrypted_data)
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed while decrypting connector account details")?;

        Ok(storage::MerchantConnectorAccountUpdate::Update {
            connector_type: Some(self.connector_type),
            connector_name: None,
            merchant_connector_id: None,
            connector_label: self.connector_label.clone(),
            connector_account_details: Box::new(encrypted_data.connector_account_details),
            test_mode: self.test_mode,
            disabled,
            payment_methods_enabled,
            metadata: self.metadata.into_untrusted_inner(),
            frm_configs,
            connector_webhook_details: match &self.connector_webhook_details {
                Some(connector_webhook_details) => Box::new(
                    connector_webhook_details
                        .encode_to_value()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .map(Some)?
                        .map(Secret::new),
                ),
                None => Box::new(None),
            },
            applepay_verified_domains: None,
            pm_auth_config: Box::new(self.pm_auth_config),
            status: Some(connector_status),
            additional_merchant_data: Box::new(encrypted_data.additional_merchant_data),
            connector_wallets_details: Box::new(encrypted_data.connector_wallets_details),
        })
    }
}

#[cfg(any(feature = "v1", feature = "v2", feature = "olap"))]
#[async_trait::async_trait]
trait MerchantConnectorAccountCreateBridge {
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key_store: domain::MerchantKeyStore,
        business_profile: &domain::Profile,
        key_manager_state: &KeyManagerState,
    ) -> RouterResult<domain::MerchantConnectorAccount>;

    async fn validate_and_get_business_profile(
        self,
        processor: &domain::Processor,
        db: &dyn AccountsStorageInterface,
    ) -> RouterResult<domain::Profile>;
}

#[cfg(all(feature = "v2", feature = "olap"))]
#[async_trait::async_trait]
impl MerchantConnectorAccountCreateBridge for api::MerchantConnectorCreate {
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key_store: domain::MerchantKeyStore,
        business_profile: &domain::Profile,
        key_manager_state: &KeyManagerState,
    ) -> RouterResult<domain::MerchantConnectorAccount> {
        // If connector label is not passed in the request, generate one
        let connector_label = self.get_connector_label(business_profile.profile_name.clone());
        let frm_configs = self.get_frm_config_as_secret();
        let payment_methods_enabled = self.payment_methods_enabled;
        // Validate Merchant api details and return error if not in correct format
        let auth = types::ConnectorAuthType::from_option_secret_value(
            self.connector_account_details.clone(),
        )
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "connector_account_details".into(),
            expected_format: "auth_type and api_key".to_string(),
        })?;

        let connector_auth_type_and_metadata_validation = ConnectorAuthTypeAndMetadataValidation {
            connector_name: &self.connector_name,
            auth_type: &auth,
            connector_meta_data: &self.metadata.clone().into_untrusted_inner(),
        };
        connector_auth_type_and_metadata_validation.validate_auth_and_metadata_type()?;
        let connector_status_and_disabled_validation = ConnectorStatusAndDisabledValidation {
            status: &self.status,
            disabled: &self.disabled,
            auth: &auth,
            current_status: &api_enums::ConnectorStatus::Active,
        };
        let (connector_status, disabled) =
            connector_status_and_disabled_validation.validate_status_and_disabled()?;

        let identifier = km_types::Identifier::Merchant(business_profile.merchant_id.clone());
        let merchant_recipient_data = if let Some(data) = &self.additional_merchant_data {
            Some(
                process_open_banking_connectors(
                    state,
                    &business_profile.merchant_id,
                    &auth,
                    &self.connector_type,
                    &self.connector_name,
                    types::AdditionalMerchantData::foreign_from(data.clone()),
                    &key_store,
                )
                .await?,
            )
        } else {
            None
        }
        .map(|data| {
            serde_json::to_value(types::AdditionalMerchantData::OpenBankingRecipientData(
                data,
            ))
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize MerchantRecipientData")?;

        let encrypted_data = domain_types::crypto_operation(
            key_manager_state,
            type_name!(domain::MerchantConnectorAccount),
            domain_types::CryptoOperation::BatchEncrypt(
                FromRequestEncryptableMerchantConnectorAccount::to_encryptable(
                    FromRequestEncryptableMerchantConnectorAccount {
                        connector_account_details: self.connector_account_details.ok_or(
                            errors::ApiErrorResponse::MissingRequiredField {
                                field_name: "connector_account_details".into(),
                            },
                        )?,
                        connector_wallets_details:
                            helpers::get_connector_wallets_details_with_apple_pay_certificates(
                                &self.metadata.clone().into_untrusted_inner(),
                                &self.connector_wallets_details,
                            )
                            .await?,
                        additional_merchant_data: merchant_recipient_data.map(Secret::new),
                    },
                ),
            ),
            identifier.clone(),
            key_store.key.peek(),
        )
        .await
        .and_then(|val| val.try_into_batchoperation())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while decrypting connector account details".to_string())?;

        let encrypted_data =
            FromRequestEncryptableMerchantConnectorAccount::from_encryptable(encrypted_data)
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed while decrypting connector account details")?;

        let feature_metadata = self
            .feature_metadata
            .as_ref()
            .map(ForeignTryFrom::foreign_try_from)
            .transpose()?;
        Ok(domain::MerchantConnectorAccount {
            merchant_id: business_profile.merchant_id.clone(),
            connector_type: self.connector_type,
            connector_name: self.connector_name,
            connector_account_details: encrypted_data.connector_account_details,
            payment_methods_enabled,
            disabled,
            metadata: self.metadata.clone().into_untrusted_inner(),
            frm_configs,
            connector_label: Some(connector_label.clone()),
            created_at: date_time::now(),
            modified_at: date_time::now(),
            id: common_utils::generate_merchant_connector_account_id_of_default_length(),
            connector_webhook_details: match self.connector_webhook_details {
                Some(connector_webhook_details) => {
                    connector_webhook_details.encode_to_value(
                    )
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(format!("Failed to serialize api_models::admin::MerchantConnectorWebhookDetails for Merchant: {:?}", business_profile.merchant_id))
                    .map(Some)?
                    .map(Secret::new)
                }
                None => None,
            },
            profile_id: business_profile.get_id().to_owned(),
            applepay_verified_domains: None,
            pm_auth_config: self.pm_auth_config.clone(),
            status: connector_status,
            connector_wallets_details: encrypted_data.connector_wallets_details,
            additional_merchant_data: encrypted_data.additional_merchant_data,
            version: common_types::consts::API_VERSION,
            feature_metadata,
        })
    }

    async fn validate_and_get_business_profile(
        self,
        processor: &domain::Processor,
        db: &dyn AccountsStorageInterface,
    ) -> RouterResult<domain::Profile> {
        let profile_id = self.profile_id;
        // Check whether this profile belongs to the merchant

        let business_profile =
            core_utils::validate_and_get_business_profile(db, processor, Some(&profile_id))
                .await?
                .get_required_value("Profile")
                .change_context(errors::ApiErrorResponse::ProfileNotFound {
                    id: profile_id.get_string_repr().to_owned(),
                })?;

        Ok(business_profile)
    }
}

#[cfg(feature = "v1")]
struct PaymentMethodsEnabled<'a> {
    payment_methods_enabled: &'a Option<Vec<api_models::admin::PaymentMethodsEnabled>>,
}

#[cfg(feature = "v1")]
impl PaymentMethodsEnabled<'_> {
    fn get_payment_methods_enabled(&self) -> RouterResult<Option<Vec<pii::SecretSerdeValue>>> {
        let mut vec = Vec::new();
        let payment_methods_enabled = match self.payment_methods_enabled.clone() {
            Some(val) => {
                for pm in val.into_iter() {
                    let pm_value = pm
                        .encode_to_value()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable(
                            "Failed while encoding to serde_json::Value, PaymentMethod",
                        )?;
                    vec.push(Secret::new(pm_value))
                }
                Some(vec)
            }
            None => None,
        };
        Ok(payment_methods_enabled)
    }
}

#[cfg(all(feature = "v1", feature = "olap"))]
#[async_trait::async_trait]
impl MerchantConnectorAccountCreateBridge for api::MerchantConnectorCreate {
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key_store: domain::MerchantKeyStore,
        business_profile: &domain::Profile,
        key_manager_state: &KeyManagerState,
    ) -> RouterResult<domain::MerchantConnectorAccount> {
        // If connector label is not passed in the request, generate one
        let connector_label = self
            .connector_label
            .clone()
            .or(core_utils::get_connector_label(
                self.business_country,
                self.business_label.as_ref(),
                self.business_sub_label.as_ref(),
                &self.connector_name.to_string(),
            ))
            .unwrap_or(format!(
                "{}_{}",
                self.connector_name, business_profile.profile_name
            ));
        let payment_methods_enabled = PaymentMethodsEnabled {
            payment_methods_enabled: &self.payment_methods_enabled,
        };
        let payment_methods_enabled = payment_methods_enabled.get_payment_methods_enabled()?;
        let frm_configs = self.get_frm_config_as_secret();
        // Validate Merchant api details and return error if not in correct format
        let auth = types::ConnectorAuthType::from_option_secret_value(
            self.connector_account_details.clone(),
        )
        .change_context(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "connector_account_details".into(),
            expected_format: "auth_type and api_key".to_string(),
        })?;

        let connector_auth_type_and_metadata_validation = ConnectorAuthTypeAndMetadataValidation {
            connector_name: &self.connector_name,
            auth_type: &auth,
            connector_meta_data: &self.metadata.clone().into_untrusted_inner(),
        };
        connector_auth_type_and_metadata_validation.validate_auth_and_metadata_type()?;
        let connector_status_and_disabled_validation = ConnectorStatusAndDisabledValidation {
            status: &self.status,
            disabled: &self.disabled,
            auth: &auth,
            current_status: &api_enums::ConnectorStatus::Active,
        };
        let (connector_status, disabled) =
            connector_status_and_disabled_validation.validate_status_and_disabled()?;
        let identifier = km_types::Identifier::Merchant(business_profile.merchant_id.clone());
        let merchant_recipient_data = if let Some(data) = &self.additional_merchant_data {
            Some(
                process_open_banking_connectors(
                    state,
                    &business_profile.merchant_id,
                    &auth,
                    &self.connector_type,
                    &self.connector_name,
                    types::AdditionalMerchantData::foreign_from(data.clone()),
                    &key_store,
                )
                .await?,
            )
        } else {
            None
        }
        .map(|data| {
            serde_json::to_value(types::AdditionalMerchantData::OpenBankingRecipientData(
                data,
            ))
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize MerchantRecipientData")?;

        let encrypted_data = domain_types::crypto_operation(
            key_manager_state,
            type_name!(domain::MerchantConnectorAccount),
            domain_types::CryptoOperation::BatchEncrypt(
                FromRequestEncryptableMerchantConnectorAccount::to_encryptable(
                    FromRequestEncryptableMerchantConnectorAccount {
                        connector_account_details: self.connector_account_details.ok_or(
                            errors::ApiErrorResponse::MissingRequiredField {
                                field_name: "connector_account_details".into(),
                            },
                        )?,
                        connector_wallets_details:
                            helpers::get_connector_wallets_details_with_apple_pay_certificates(
                                &self.metadata.clone().into_untrusted_inner(),
                                &self.connector_wallets_details,
                            )
                            .await?,
                        additional_merchant_data: merchant_recipient_data.map(Secret::new),
                        apple_pay_certificates_encrypted: None,
                        // The webhook token set is minted through the closed
                        // loop token framework right after the account is
                        // inserted; a TokenSet cannot be built here.
                        webhook_token: None,
                    },
                ),
            ),
            identifier.clone(),
            key_store.key.peek(),
        )
        .await
        .and_then(|val| val.try_into_batchoperation())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while decrypting connector account details".to_string())?;

        let encrypted_data =
            FromRequestEncryptableMerchantConnectorAccount::from_encryptable(encrypted_data)
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed while decrypting connector account details")?;

        Ok(domain::MerchantConnectorAccount {
            merchant_id: business_profile.merchant_id.clone(),
            connector_type: self.connector_type,
            connector_name: self.connector_name.to_string(),
            merchant_connector_id: common_utils::generate_merchant_connector_account_id_of_default_length(),
            connector_account_details: encrypted_data.connector_account_details,
            payment_methods_enabled,
            disabled,
            metadata: self.metadata.clone().into_untrusted_inner(),
            frm_configs,
            connector_label: Some(connector_label.clone()),
            created_at: date_time::now(),
            modified_at: date_time::now(),
            connector_webhook_details: match self.connector_webhook_details {
                Some(connector_webhook_details) => {
                    connector_webhook_details.encode_to_value(
                    )
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(format!("Failed to serialize api_models::admin::MerchantConnectorWebhookDetails for Merchant: {:?}", business_profile.merchant_id))
                    .map(Some)?
                    .map(Secret::new)
                }
                None => None,
            },
            webhook_token: None,
            profile_id: business_profile.get_id().to_owned(),
            applepay_verified_domains: None,
            pm_auth_config: self.pm_auth_config.clone(),
            status: connector_status,
            connector_wallets_details: encrypted_data.connector_wallets_details,
            test_mode: self.test_mode,
            business_country: self.business_country,
            business_label: self.business_label.clone(),
            business_sub_label: self.business_sub_label.clone(),
            additional_merchant_data: encrypted_data.additional_merchant_data,
            version: common_types::consts::API_VERSION,
            connector_webhook_registration_details: None,
            apple_pay_certificates: None,
            apple_pay_certificates_encrypted: None,
        })
    }

    /// If profile_id is not passed, use default profile if available, or
    /// If business_details (business_country and business_label) are passed, get the business_profile
    /// or return a `MissingRequiredField` error
    async fn validate_and_get_business_profile(
        self,
        processor: &domain::Processor,
        db: &dyn AccountsStorageInterface,
    ) -> RouterResult<domain::Profile> {
        match self
            .profile_id
            .or(processor.get_account().default_profile.clone())
        {
            Some(profile_id) => {
                // Check whether this business profile belongs to the merchant

                let business_profile =
                    core_utils::validate_and_get_business_profile(db, processor, Some(&profile_id))
                        .await?
                        .get_required_value("Profile")
                        .change_context(errors::ApiErrorResponse::ProfileNotFound {
                            id: profile_id.get_string_repr().to_owned(),
                        })?;

                Ok(business_profile)
            }
            None => match self.business_country.zip(self.business_label) {
                Some((business_country, business_label)) => {
                    let profile_name = format!("{business_country}_{business_label}");
                    let business_profile = db
                        .find_business_profile_by_profile_name_merchant_id(
                            processor.get_key_store(),
                            &profile_name,
                            processor.get_account().get_id(),
                        )
                        .await
                        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                            id: profile_name,
                        })?;

                    Ok(business_profile)
                }
                _ => Err(report!(errors::ApiErrorResponse::MissingRequiredField {
                    field_name: "profile_id or business_country, business_label".into()
                })),
            },
        }
    }
}

#[cfg(feature = "v1")]
pub async fn connector_webhook_base_url(
    state: &SessionState,
    connector_name: api_enums::Connector,
) -> RouterResult<&str> {
    use hyperswitch_interfaces::api::ConnectorSpecifications;

    use crate::core::webhooks::incoming::get_connector_by_connector_name;

    let connector_name_string = connector_name.to_string();
    let connector = if api_enums::convert_tax_connector(&connector_name_string).is_some() {
        api::TaxCalculateConnectorData::get_connector_by_name(&connector_name_string)?.connector
    } else {
        get_connector_by_connector_name(state, &connector_name_string, None)?.0
    };

    let connector_requires_mtls = connector.is_webhook_mtls_required();
    let mtls_verification_enabled = crate::core::configs::dimension_state::Dimensions::new()
        .with_connector(connector_name)
        .get_incoming_webhook_mtls_verification_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;
    state.get_webhook_base_url(connector_requires_mtls, mtls_verification_enabled)
}

pub async fn create_connector(
    state: SessionState,
    req: api::MerchantConnectorCreate,
    processor: domain::Processor,
    auth_profile_id: Option<id_type::ProfileId>,
) -> RouterResponse<api_models::admin::MerchantConnectorResponse> {
    if let Some(details) = &req.connector_webhook_details {
        details
            .validate()
            .map_err(|message| errors::ApiErrorResponse::InvalidRequestData { message })?;
    }
    let key_manager_state = &(&state).into();
    #[cfg(feature = "dummy_connector")]
    fp_utils::when(
        req.connector_name
            .validate_dummy_connector_create(state.conf.dummy_connector.enabled),
        || {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Invalid connector name".to_string(),
            })
        },
    )?;

    fp_utils::when(
        processor.get_account().merchant_account_type == MerchantAccountType::Connected
            && api_models::enums::VaultConnectors::try_from(req.connector_name).is_ok(),
        || {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message:
                    "Vault connectors can only be configured by platform or standard merchants, not connected merchants"
                        .to_string(),
            })
        },
    )?;

    fp_utils::when(
        processor.get_account().merchant_account_type == MerchantAccountType::Platform
            && api_models::enums::VaultConnectors::try_from(req.connector_name).is_err(),
        || {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Platform merchants can only configure vault connectors".to_string(),
            })
        },
    )?;

    let connector_metadata = ConnectorMetadata {
        connector_metadata: &req.metadata.clone().into_untrusted_inner(),
    };

    let merchant_id = processor.get_account().get_id();

    connector_metadata.validate_apple_pay_certificates_in_mca_metadata()?;

    #[cfg(feature = "v1")]
    helpers::validate_business_details(
        req.business_country,
        req.business_label.as_ref(),
        &processor,
    )?;

    let business_profile = req
        .clone()
        .validate_and_get_business_profile(&processor, state.accounts_store.as_ref())
        .await?;
    core_utils::validate_profile_id_from_auth_layer(auth_profile_id, &business_profile)?;

    #[cfg(feature = "v2")]
    if req.connector_type == common_enums::ConnectorType::BillingProcessor {
        let profile_wrapper = ProfileWrapper::new(business_profile.clone());
        profile_wrapper
            .update_revenue_recovery_algorithm_under_profile(
                state.accounts_store.as_ref(),
                key_manager_state,
                processor.get_key_store(),
                common_enums::RevenueRecoveryAlgorithmType::Monitoring,
            )
            .await?;
    }

    let pm_auth_config_validation = PMAuthConfigValidation {
        connector_type: &req.connector_type,
        pm_auth_config: &req.pm_auth_config,
        state: &state,
        merchant_id,
        profile_id: business_profile.get_id(),
    };
    pm_auth_config_validation.validate_pm_auth_config().await?;

    let connector_type_and_connector_enum = ConnectorTypeAndConnectorName {
        connector_type: &req.connector_type,
        connector_name: &req.connector_name,
    };
    let routable_connector = connector_type_and_connector_enum.get_routable_connector()?;

    // The purpose of this merchant account update is just to update the
    // merchant account `modified_at` field for KGraph cache invalidation
    state
        .accounts_store
        .update_specific_fields_in_merchant(
            merchant_id,
            storage::MerchantAccountUpdate::ModifiedAtUpdate,
            processor.get_key_store(),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error updating the merchant account when creating payment connector")?;

    let merchant_connector_account = req
        .clone()
        .create_domain_model_from_request(
            &state,
            processor.get_key_store().inner().clone(),
            &business_profile,
            key_manager_state,
        )
        .await?;

    let mca = state
        .accounts_store
        .insert_merchant_connector_account(
            merchant_connector_account.clone(),
            processor.get_key_store(),
        )
        .await
        .to_duplicate_response(
            errors::ApiErrorResponse::DuplicateMerchantConnectorAccount {
                profile_id: business_profile.get_id().get_string_repr().to_owned(),
                connector_label: merchant_connector_account
                    .connector_label
                    .unwrap_or_default(),
            },
        )?;

    // Mint the initial webhook token set: a TokenSet can only be created
    // through the closed loop token framework's store orchestration, which
    // persists it onto the account just inserted.
    #[cfg(feature = "v1")]
    let outcome = common_utils::closed_loop_token::mint_token(
        &McaWebhookTokenStore {
            state: &state,
            key_store: processor.get_key_store(),
        },
        mca,
    )
    .await?;
    #[cfg(feature = "v1")]
    let mca = &outcome.owner;

    // redact cgraph cache on new connector creation
    redact_cgraph_cache(&state, merchant_id, business_profile.get_id()).await?;

    #[cfg(feature = "v1")]
    disputes::schedule_dispute_sync_task(&state, &business_profile, mca).await?;

    #[cfg(feature = "v1")]
    //update merchant default config
    let merchant_default_config_update = MerchantDefaultConfigUpdate {
        routable_connector: &routable_connector,
        merchant_connector_id: &mca.get_id(),
        state: &state,
        merchant_id,
        profile_id: business_profile.get_id(),
        transaction_type: &req.get_transaction_type(),
        business_profile: &business_profile,
        key_store: processor.get_key_store(),
    };

    #[cfg(feature = "v2")]
    //update merchant default config
    let merchant_default_config_update = DefaultFallbackRoutingConfigUpdate {
        routable_connector: &routable_connector,
        merchant_connector_id: &mca.get_id(),
        state: &state,
        business_profile,
        key_store: processor.get_key_store().inner().to_owned(),
        key_manager_state,
    };

    merchant_default_config_update
        .retrieve_and_update_default_fallback_routing_algorithm_if_routable_connector_exists()
        .await?;

    metrics::MCA_CREATE.add(
        1,
        router_env::metric_attributes!(
            ("connector", req.connector_name.to_string()),
            ("merchant", merchant_id.clone()),
        ),
    );

    // The full token is shown only once, in the create response
    #[cfg(feature = "v1")]
    let mca_response = minted_connector_account_to_response(&state, outcome).await?;
    #[cfg(feature = "v2")]
    let mca_response: api_models::admin::MerchantConnectorResponse = mca.foreign_try_into()?;
    Ok(service_api::ApplicationResponse::Json(mca_response))
}

#[cfg(feature = "v1")]
async fn validate_pm_auth(
    val: pii::SecretSerdeValue,
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    platform: domain::Platform,
    profile_id: &id_type::ProfileId,
) -> RouterResponse<()> {
    let config =
        serde_json::from_value::<api_models::pm_auth::PaymentMethodAuthConfig>(val.expose())
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "invalid data received for payment method auth config".to_string(),
            })
            .attach_printable("Failed to deserialize Payment Method Auth config")?;

    // Fetching disabled MCAs too: PM auth config may reference MCAs that are
    // temporarily disabled — validation checks existence, not activity.
    let all_mcas = state.accounts_store.list_merchant_connector_accounts_without_encrypted_including_disabled_by_merchant_id_profile_id(merchant_id, profile_id)
        .await
        .change_context(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: platform
                .get_processor()
                .get_account()
                .get_id()
                .get_string_repr()
                .to_owned(),
        })?;

    for conn_choice in config.enabled_payment_methods {
        all_mcas
            .iter()
            .find(|mca| mca.get_id() == conn_choice.mca_id)
            .ok_or(errors::ApiErrorResponse::GenericNotFoundError {
                message: "payment method auth connector account not found".to_string(),
            })?;
    }

    Ok(services::ApplicationResponse::StatusOk)
}

#[cfg(feature = "v1")]
pub async fn retrieve_connector(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api_models::admin::MerchantConnectorResponse> {
    let mca = state
        .accounts_store
        .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
            processor.get_account().get_id(),
            &merchant_connector_id,
            processor.get_key_store(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: merchant_connector_id.get_string_repr().to_string(),
        })?;
    core_utils::validate_profile_id_from_auth_layer(profile_id, &mca)?;

    let response = connector_account_to_response(&state, mca).await?;

    Ok(service_api::ApplicationResponse::Json(response))
}

#[cfg(feature = "v2")]
pub async fn retrieve_connector(
    state: SessionState,
    processor: domain::Processor,
    id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api_models::admin::MerchantConnectorResponse> {
    let merchant_id = processor.get_account().get_id();

    let mca = state
        .accounts_store
        .find_merchant_connector_account_by_id(&id, processor.get_key_store())
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: id.clone().get_string_repr().to_string(),
        })?;

    // Validate if the merchant_id sent in the request is valid
    if mca.merchant_id != *merchant_id {
        return Err(errors::ApiErrorResponse::InvalidRequestData {
            message: format!(
                "Invalid merchant_id {} provided for merchant_connector_account {:?}",
                merchant_id.get_string_repr(),
                id
            ),
        }
        .into());
    }

    Ok(service_api::ApplicationResponse::Json(
        mca.foreign_try_into()?,
    ))
}

/// Converts a connector account into its response, with the webhook token in the URL masked.
#[cfg(feature = "v1")]
pub async fn connector_account_to_response(
    state: &SessionState,
    mca: domain::MerchantConnectorAccount,
) -> RouterResult<api_models::admin::MerchantConnectorResponse> {
    let connector_name = api_enums::Connector::from_str(&mca.connector_name)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Invalid connector name on merchant connector account")?;
    let webhook_base_url = connector_webhook_base_url(state, connector_name).await?;

    api_models::admin::MerchantConnectorResponse::foreign_try_from((mca, webhook_base_url))
}

/// Converts a freshly minted connector account into its response: like
/// [`connector_account_to_response`], but with the webhook URL revealed in
/// full, the mint outcome being the witness that permits the one-time reveal.
#[cfg(feature = "v1")]
pub async fn minted_connector_account_to_response(
    state: &SessionState,
    outcome: common_utils::closed_loop_token::MintTokenOutcome<domain::MerchantConnectorAccount>,
) -> RouterResult<api_models::admin::MerchantConnectorResponse> {
    let connector_name = api_enums::Connector::from_str(&outcome.owner.connector_name)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Invalid connector name on merchant connector account")?;
    let webhook_base_url = connector_webhook_base_url(state, connector_name).await?;
    let webhook_url = outcome.owner.get_webhook_url(webhook_base_url);
    let secure_webhook_url = Some(api_models::admin::SecureWebhookUrl::Revealed(
        outcome.reveal_webhook_url(webhook_url),
    ));

    Ok(api_models::admin::MerchantConnectorResponse {
        secure_webhook_url,
        ..api_models::admin::MerchantConnectorResponse::foreign_try_from((
            outcome.owner,
            webhook_base_url,
        ))?
    })
}

#[cfg(feature = "v1")]
async fn find_connector_account_for_webhook_token(
    state: &SessionState,
    processor: &domain::Processor,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: &id_type::MerchantConnectorAccountId,
) -> RouterResult<domain::MerchantConnectorAccount> {
    let account = state
        .accounts_store
        .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
            processor.get_account().get_id(),
            merchant_connector_id,
            processor.get_key_store(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: merchant_connector_id.get_string_repr().to_string(),
        })?;
    core_utils::validate_profile_id_from_auth_layer(profile_id, &account)?;
    Ok(account)
}

/// [`closed_loop_token::TokenSetStore`] for the connector webhook token: the
/// set is envelope-encrypted with the merchant key and stored in the
/// `webhook_token` column of the merchant connector account.
#[cfg(feature = "v1")]
pub(crate) struct McaWebhookTokenStore<'a> {
    pub(crate) state: &'a SessionState,
    pub(crate) key_store: &'a domain::MerchantKeyStore,
}

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl common_utils::closed_loop_token::TokenSetStore for McaWebhookTokenStore<'_> {
    type Owner = domain::MerchantConnectorAccount;
    type Error = error_stack::Report<errors::ApiErrorResponse>;

    /// A merchant may rotate again before the connector has adopted the
    /// previously minted URL; keep a bounded number of unverified candidate
    /// tokens, set by the `webhook_token.max_candidate_tokens` deployment
    /// config (default 100). The default token generator (UUIDv4), unbounded
    /// candidate TTL, and unbounded retiring grace period are used.
    fn max_candidate_tokens(&self) -> std::num::NonZeroUsize {
        self.state.conf.webhook_token.max_candidate_tokens
    }

    fn load_token_set(
        &self,
        owner: &Self::Owner,
    ) -> Option<common_utils::closed_loop_token::TokenSet> {
        owner.get_webhook_token_set().cloned()
    }

    async fn store_token_set(
        &self,
        owner: Self::Owner,
        token_set: common_utils::closed_loop_token::TokenSet,
    ) -> Result<Self::Owner, Self::Error> {
        let encrypted_token = domain_types::crypto_operation::<
            EncryptedJsonType<common_utils::closed_loop_token::TokenSet>,
            hyperswitch_masking::WithType,
        >(
            &self.state.into(),
            type_name!(domain::MerchantConnectorAccount),
            domain_types::CryptoOperation::Encrypt(Secret::new(EncryptedJsonType::from(token_set))),
            km_types::Identifier::Merchant(self.key_store.merchant_id.clone()),
            self.key_store.key.peek(),
        )
        .await
        .and_then(|value| value.try_into_operation())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to encrypt webhook token")?;
        let update = domain::MerchantConnectorAccountUpdate::WebhookTokenUpdate {
            webhook_token: encrypted_token,
        };
        self.state
            .accounts_store
            .update_merchant_connector_account(
                owner,
                behaviour::ForeignInto::foreign_into(update),
                self.key_store,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update webhook token")
    }
}

#[cfg(feature = "v1")]
/// Mints the first webhook token for an account that has none: the returned
/// URL is immediately the active one. Rejected when a token set is already
/// configured — starting a rotation must be an explicit choice (the rotate
/// endpoint), never the accident of a retried generate.
#[cfg(feature = "v1")]
pub async fn generate_connector_webhook_token(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api_models::admin::MerchantConnectorWebhookTokenResponse> {
    mint_connector_webhook_token(
        state,
        processor,
        profile_id,
        merchant_connector_id,
        TokenSetExpectation::Absent,
    )
    .await
}

/// Mints a candidate token into an existing token set: the current token keeps
/// authenticating, and the returned URL carries the candidate until the
/// connector is seen using it. Rejected when no token set is configured — the
/// generate endpoint covers that case.
#[cfg(feature = "v1")]
pub async fn rotate_connector_webhook_token(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api_models::admin::MerchantConnectorWebhookTokenResponse> {
    mint_connector_webhook_token(
        state,
        processor,
        profile_id,
        merchant_connector_id,
        TokenSetExpectation::Present,
    )
    .await
}

/// Which token-set state a webhook token endpoint requires on entry.
#[cfg(feature = "v1")]
enum TokenSetExpectation {
    /// Generate: the account must not have a token set yet.
    Absent,
    /// Rotate: the account must already have a token set.
    Present,
}

#[cfg(feature = "v1")]
async fn mint_connector_webhook_token(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: id_type::MerchantConnectorAccountId,
    expectation: TokenSetExpectation,
) -> RouterResponse<api_models::admin::MerchantConnectorWebhookTokenResponse> {
    let key_store = processor.get_key_store();
    let account = find_connector_account_for_webhook_token(
        &state,
        &processor,
        profile_id,
        &merchant_connector_id,
    )
    .await?;
    match (expectation, account.get_webhook_token_set().is_some()) {
        (TokenSetExpectation::Absent, true) => {
            return Err(errors::ApiErrorResponse::PreconditionFailed {
                message:
                    "Webhook token is already configured for this merchant connector account; \
                     use the rotate endpoint"
                        .to_string(),
            }
            .into())
        }
        (TokenSetExpectation::Present, false) => {
            return Err(errors::ApiErrorResponse::PreconditionFailed {
                message: "Webhook token is not configured for this merchant connector account; \
                          use the generate endpoint"
                    .to_string(),
            }
            .into())
        }
        (TokenSetExpectation::Absent, false) | (TokenSetExpectation::Present, true) => {}
    }
    let connector_name = api_enums::Connector::from_str(&account.connector_name)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Invalid connector name on merchant connector account")?;
    let webhook_base_url = connector_webhook_base_url(&state, connector_name).await?;

    let outcome = common_utils::closed_loop_token::mint_token(
        &McaWebhookTokenStore {
            state: &state,
            key_store,
        },
        account,
    )
    .await?;
    // The URL must carry the freshly minted token (a candidate pending
    // adoption when rotating), not the owner's active token.
    let webhook_url = outcome.reveal_webhook_url(ConnectorWebhookRoute::url(
        webhook_base_url,
        &outcome.owner.connector_name,
        &outcome.owner.merchant_id,
        merchant_connector_id.get_string_repr(),
        Some(outcome.new_token.peek().to_owned()),
    ));

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::MerchantConnectorWebhookTokenResponse { webhook_url },
    ))
}

#[cfg(feature = "v1")]
pub async fn revoke_connector_webhook_token(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api_models::admin::MerchantConnectorWebhookTokenRevokeResponse> {
    let key_store = processor.get_key_store();
    let account = find_connector_account_for_webhook_token(
        &state,
        &processor,
        profile_id,
        &merchant_connector_id,
    )
    .await?;
    let outcome = common_utils::closed_loop_token::revoke_retiring_token_set(
        &McaWebhookTokenStore {
            state: &state,
            key_store,
        },
        account,
    )
    .await?
    .ok_or(errors::ApiErrorResponse::PreconditionFailed {
        message: "Webhook token is not configured for this merchant connector account".to_string(),
    })?;

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::MerchantConnectorWebhookTokenRevokeResponse {
            revoked: outcome.revoked,
        },
    ))
}

#[cfg(all(feature = "olap", feature = "v2"))]
pub async fn list_connectors_for_a_profile(
    state: SessionState,
    processor: domain::Processor,
    profile_id: id_type::ProfileId,
) -> RouterResponse<Vec<api_models::admin::MerchantConnectorListResponse>> {
    let merchant_connector_accounts = state
        .accounts_store
        .list_connector_account_by_profile_id(&profile_id, processor.get_key_store())
        .await
        .to_not_found_response(errors::ApiErrorResponse::InternalServerError)?;
    let mut response = vec![];

    for mca in merchant_connector_accounts.into_iter() {
        response.push(mca.foreign_try_into()?);
    }

    Ok(service_api::ApplicationResponse::Json(response))
}

pub async fn list_payment_connectors(
    state: SessionState,
    processor: domain::Processor,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
) -> RouterResponse<Vec<api_models::admin::MerchantConnectorListResponse>> {
    let merchant_connector_accounts = state
        .accounts_store
        .find_merchant_connector_account_without_encrypted_by_merchant_id_and_disabled_list(
            processor.get_account().get_id(),
            true,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::InternalServerError)?;
    let merchant_connector_accounts = core_utils::filter_objects_based_on_profile_id_list(
        profile_id_list,
        merchant_connector_accounts,
    );
    let mut response = vec![];

    // The can be eliminated once [#79711](https://github.com/rust-lang/rust/issues/79711) is stabilized
    for mca in merchant_connector_accounts.into_iter() {
        response.push(mca.foreign_try_into()?);
    }

    Ok(service_api::ApplicationResponse::Json(response))
}

pub async fn update_connector(
    state: SessionState,
    merchant_id: id_type::MerchantId,
    profile_id: Option<id_type::ProfileId>,
    merchant_connector_id: &id_type::MerchantConnectorAccountId,
    req: api_models::admin::MerchantConnectorUpdate,
) -> RouterResponse<api_models::admin::MerchantConnectorResponse> {
    if let Some(details) = &req.connector_webhook_details {
        details
            .validate()
            .map_err(|message| errors::ApiErrorResponse::InvalidRequestData { message })?;
    }
    let db = state.store.as_ref();
    let key_manager_state = &(&state).into();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let mca = req
        .clone()
        .get_merchant_connector_account_from_id(
            state.accounts_store.as_ref(),
            &merchant_id,
            merchant_connector_id,
            &key_store,
        )
        .await?;
    core_utils::validate_profile_id_from_auth_layer(profile_id, &mca)?;

    let platform = domain::Platform::new(
        merchant_account.clone(),
        key_store.clone(),
        merchant_account,
        key_store.clone(),
        None,
    );
    let payment_connector = req
        .clone()
        .create_domain_model_from_request(&state, &mca, key_manager_state, &platform)
        .await?;

    // Profile id should always be present
    let profile_id = mca.profile_id.clone();

    let request_connector_label = req.connector_label;

    let updated_mca =
        state
            .accounts_store
            .update_merchant_connector_account(
                mca.clone(),
                behaviour::ForeignInto::foreign_into(payment_connector),
                &key_store,
            )
            .await
            .change_context(
                errors::ApiErrorResponse::DuplicateMerchantConnectorAccount {
                    profile_id: profile_id.get_string_repr().to_owned(),
                    connector_label: request_connector_label.unwrap_or_default(),
                },
            )
            .attach_printable_lazy(|| {
                format!(
                    "Failed while updating MerchantConnectorAccount: id: {merchant_connector_id:?}",
                )
            })?;

    // redact cgraph cache on connector updation
    redact_cgraph_cache(&state, &merchant_id, &profile_id).await?;

    // Fetch business profile for routing update
    #[cfg(feature = "v1")]
    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(&key_store, &mca.profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: mca.profile_id.get_string_repr().to_owned(),
        })?;

    // redact routing cache on connector updation
    #[cfg(feature = "v1")]
    let merchant_config = MerchantDefaultConfigUpdate {
        routable_connector: &Some(
            euclid::enums::RoutableConnectors::from_str(&mca.connector_name).map_err(|_| {
                errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "connector_name".into(),
                }
            })?,
        ),
        merchant_connector_id: &mca.get_id(),
        state: &state,
        merchant_id: &merchant_id,
        profile_id: &mca.profile_id,
        transaction_type: &mca.connector_type.into(),
        business_profile: &business_profile,
        key_store: &key_store,
    };

    #[cfg(feature = "v1")]
    if req.disabled.unwrap_or(false) {
        merchant_config
            .retrieve_and_delete_from_default_fallback_routing_algorithm_if_routable_connector_exists()
            .await?;
    } else {
        merchant_config
            .retrieve_and_update_default_fallback_routing_algorithm_if_routable_connector_exists()
            .await?;
    }

    #[cfg(feature = "v1")]
    let response = connector_account_to_response(&state, updated_mca).await?;
    #[cfg(feature = "v2")]
    let response = updated_mca.foreign_try_into()?;

    Ok(service_api::ApplicationResponse::Json(response))
}

#[cfg(feature = "v1")]
pub async fn delete_connector(
    state: SessionState,
    merchant_id: id_type::MerchantId,
    merchant_connector_id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api::MerchantConnectorDeleteResponse> {
    let db = state.store.as_ref();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let _merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let mca = state
        .accounts_store
        .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
            &merchant_id,
            &merchant_connector_id,
            &key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: merchant_connector_id.get_string_repr().to_string(),
        })?;

    let is_deleted = state
        .accounts_store
        .delete_merchant_connector_account_by_merchant_id_merchant_connector_id(&mca)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: merchant_connector_id.get_string_repr().to_string(),
        })?;

    // Fetch business profile for routing update
    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(&key_store, &mca.profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: mca.profile_id.get_string_repr().to_owned(),
        })?;

    // delete the mca from the config as well
    let merchant_default_config_delete = MerchantDefaultConfigUpdate {
        routable_connector: &Some(
            euclid::enums::RoutableConnectors::from_str(&mca.connector_name).map_err(|_| {
                errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "connector_name".into(),
                }
            })?,
        ),
        merchant_connector_id: &mca.get_id(),
        state: &state,
        merchant_id: &merchant_id,
        profile_id: &mca.profile_id,
        transaction_type: &mca.connector_type.into(),
        business_profile: &business_profile,
        key_store: &key_store,
    };

    merchant_default_config_delete
        .retrieve_and_delete_from_default_fallback_routing_algorithm_if_routable_connector_exists()
        .await?;

    // redact cgraph cache on connector deletion
    redact_cgraph_cache(&state, &merchant_id, &mca.profile_id).await?;
    let response = api::MerchantConnectorDeleteResponse {
        merchant_id,
        merchant_connector_id,
        deleted: is_deleted,
    };
    Ok(service_api::ApplicationResponse::Json(response))
}

#[cfg(feature = "v2")]
pub async fn delete_connector(
    state: SessionState,
    platform: domain::Platform,
    id: id_type::MerchantConnectorAccountId,
) -> RouterResponse<api::MerchantConnectorDeleteResponse> {
    let key_manager_state = &(&state).into();

    let merchant_id = platform.get_processor().get_account().get_id();

    let mca = state
        .accounts_store
        .find_merchant_connector_account_by_id(&id, platform.get_processor().get_key_store())
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: id.clone().get_string_repr().to_string(),
        })?;

    // Validate if the merchant_id sent in the request is valid
    if mca.merchant_id != *merchant_id {
        return Err(errors::ApiErrorResponse::InvalidRequestData {
            message: format!(
                "Invalid merchant_id {} provided for merchant_connector_account {:?}",
                merchant_id.get_string_repr(),
                id
            ),
        }
        .into());
    }

    let is_deleted = state
        .accounts_store
        .delete_merchant_connector_account_by_id(&id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: id.clone().get_string_repr().to_string(),
        })?;

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(
            platform.get_processor().get_key_store(),
            &mca.profile_id,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: mca.profile_id.get_string_repr().to_owned(),
        })?;

    let merchant_default_config_delete = DefaultFallbackRoutingConfigUpdate {
        routable_connector: &Some(
            euclid::enums::RoutableConnectors::from_str(&mca.connector_name.to_string()).map_err(
                |_| errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "connector_name".into(),
                },
            )?,
        ),
        merchant_connector_id: &mca.get_id(),
        state: &state,
        business_profile,
        key_store: platform.get_processor().get_key_store().inner().to_owned(),
        key_manager_state,
    };

    merchant_default_config_delete
        .retrieve_and_delete_from_default_fallback_routing_algorithm_if_routable_connector_exists()
        .await?;

    let response = api::MerchantConnectorDeleteResponse {
        merchant_id: merchant_id.clone(),
        id,
        deleted: is_deleted,
    };
    Ok(service_api::ApplicationResponse::Json(response))
}

pub async fn kv_for_merchant(
    state: SessionState,
    merchant_id: id_type::MerchantId,
    enable: bool,
) -> RouterResponse<api_models::admin::ToggleKVResponse> {
    let db = state.store.as_ref();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    // check if the merchant account exists
    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let updated_merchant_account = match (enable, merchant_account.storage_scheme) {
        (true, MerchantStorageScheme::RedisKv) | (false, MerchantStorageScheme::PostgresOnly) => {
            Ok(merchant_account)
        }
        (true, MerchantStorageScheme::PostgresOnly) => {
            if state.conf.as_ref().is_kv_soft_kill_mode() {
                Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Kv cannot be enabled when application is in soft_kill_mode"
                        .to_owned(),
                })?
            }

            state
                .accounts_store
                .update_merchant(
                    merchant_account,
                    storage::MerchantAccountUpdate::StorageSchemeUpdate {
                        storage_scheme: MerchantStorageScheme::RedisKv,
                    },
                    &key_store,
                )
                .await
        }
        (false, MerchantStorageScheme::RedisKv) => {
            state
                .accounts_store
                .update_merchant(
                    merchant_account,
                    storage::MerchantAccountUpdate::StorageSchemeUpdate {
                        storage_scheme: MerchantStorageScheme::PostgresOnly,
                    },
                    &key_store,
                )
                .await
        }
    }
    .map_err(|error| {
        error
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("failed to switch merchant_storage_scheme")
    })?;
    let kv_status = matches!(
        updated_merchant_account.storage_scheme,
        MerchantStorageScheme::RedisKv
    );

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::ToggleKVResponse {
            merchant_id: updated_merchant_account.get_id().to_owned(),
            kv_enabled: kv_status,
        },
    ))
}

pub async fn toggle_kv_for_all_merchants(
    state: SessionState,
    enable: bool,
) -> RouterResponse<api_models::admin::ToggleAllKVResponse> {
    let storage_scheme = if enable {
        MerchantStorageScheme::RedisKv
    } else {
        MerchantStorageScheme::PostgresOnly
    };

    let total_update = state
        .accounts_store
        .update_all_merchant_account(storage::MerchantAccountUpdate::StorageSchemeUpdate {
            storage_scheme,
        })
        .await
        .map_err(|error| {
            error
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to switch merchant_storage_scheme for all merchants")
        })?;

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::ToggleAllKVResponse {
            total_updated: total_update,
            kv_enabled: enable,
        },
    ))
}

pub async fn check_merchant_account_kv_status(
    state: SessionState,
    merchant_id: id_type::MerchantId,
) -> RouterResponse<api_models::admin::ToggleKVResponse> {
    let db = state.store.as_ref();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    // check if the merchant account exists
    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let kv_status = matches!(
        merchant_account.storage_scheme,
        MerchantStorageScheme::RedisKv
    );

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::ToggleKVResponse {
            merchant_id: merchant_account.get_id().to_owned(),
            kv_enabled: kv_status,
        },
    ))
}

pub fn get_frm_config_as_secret(
    frm_configs: Option<Vec<api_models::admin::FrmConfigs>>,
) -> Option<Vec<Secret<serde_json::Value>>> {
    match frm_configs.as_ref() {
        Some(frm_value) => {
            let configs_for_frm_value: Vec<Secret<serde_json::Value>> = frm_value
                .iter()
                .map(|config| {
                    config
                        .encode_to_value()
                        .change_context(errors::ApiErrorResponse::ConfigNotFound)
                        .map(Secret::new)
                })
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some(configs_for_frm_value)
        }
        None => None,
    }
}

#[cfg(feature = "v1")]
pub async fn create_and_insert_business_profile(
    state: &SessionState,
    request: api::ProfileCreate,
    merchant_account: domain::MerchantAccount,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<domain::Profile> {
    let business_profile_new =
        admin::create_profile_from_merchant_account(state, merchant_account, request, key_store)
            .await?;

    let profile_name = business_profile_new.profile_name.clone();

    state
        .accounts_store
        .insert_business_profile(key_store, business_profile_new)
        .await
        .to_duplicate_response(errors::ApiErrorResponse::GenericDuplicateError {
            message: format!(
                "Business Profile with the profile_name {profile_name} already exists"
            ),
        })
        .attach_printable("Failed to insert Business profile because of duplication error")
}

#[cfg(feature = "olap")]
#[async_trait::async_trait]
trait ProfileCreateBridge {
    #[cfg(feature = "v1")]
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        processor: &domain::Processor,
    ) -> RouterResult<domain::Profile>;

    #[cfg(feature = "v2")]
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key: &domain::MerchantKeyStore,
        merchant_id: &id_type::MerchantId,
    ) -> RouterResult<domain::Profile>;
}

#[cfg(feature = "olap")]
#[async_trait::async_trait]
impl ProfileCreateBridge for api::ProfileCreate {
    #[cfg(feature = "v1")]
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        processor: &domain::Processor,
    ) -> RouterResult<domain::Profile> {
        use common_utils::ext_traits::AsyncExt;

        if let Some(session_expiry) = &self.session_expiry {
            helpers::validate_session_expiry(session_expiry.to_owned())?;
        }

        if let Some(intent_fulfillment_expiry) = self.intent_fulfillment_time {
            helpers::validate_intent_fulfillment_expiry(intent_fulfillment_expiry)?;
        }

        if let Some(ref routing_algorithm) = self.routing_algorithm {
            let _: api_models::routing::StaticRoutingAlgorithm = routing_algorithm
                .clone()
                .parse_value("RoutingAlgorithm")
                .change_context(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "routing_algorithm".into(),
                })
                .attach_printable("Invalid routing algorithm given")?;
        }

        // Generate a unique profile id
        let profile_id = common_utils::generate_profile_id_of_default_length();
        let profile_name = self.profile_name.unwrap_or("default".to_string());

        let current_time = date_time::now();

        if let Some(url) = self
            .webhook_details
            .as_ref()
            .and_then(|details| details.webhook_url.as_ref())
            .map(|secret| secret.peek())
        {
            outbound_destination::validate_destination(
                url,
                state.conf.proxy.bypass_proxy_hosts.as_deref(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "webhook_url is not valid".to_string(),
            })?;
        }

        let webhook_details = self.webhook_details.map(ForeignInto::foreign_into);

        let payment_response_hash_key = self
            .payment_response_hash_key
            .or(processor.get_account().payment_response_hash_key.clone())
            .unwrap_or(common_utils::crypto::generate_cryptographically_secure_random_string(64));

        let payment_link_config = self.payment_link_config.map(ForeignInto::foreign_into);
        let key_manager_state = state.into();
        let outgoing_webhook_custom_http_headers = self
            .outgoing_webhook_custom_http_headers
            .async_map(|headers| {
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    processor.get_key_store(),
                    headers,
                    type_name!(payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt outgoing webhook custom HTTP headers")?;

        let network_tokenization_credentials = self
            .network_tokenization_credentials
            .async_map(|headers| {
                cards::create_encrypted_data(&key_manager_state, processor.get_key_store(), headers)
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt network_tokenization_credentials")?;

        let payout_link_config = self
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

        let key = processor.get_key_store().key.clone().into_inner();
        let key_manager_state = state.into();

        let card_testing_secret_key = Some(Secret::new(utils::generate_id(
            consts::FINGERPRINT_SECRET_LENGTH,
            "fs",
        )));

        let card_testing_guard_config = self
            .card_testing_guard_config
            .map(CardTestingGuardConfig::foreign_from)
            .or(Some(CardTestingGuardConfig::default()));

        let mut dynamic_routing_algorithm_ref =
            routing_types::DynamicRoutingAlgorithmRef::default();

        if self.is_debit_routing_enabled == Some(true) {
            routing::helpers::create_merchant_in_decision_engine_if_not_exists(
                state,
                &profile_id,
                &mut dynamic_routing_algorithm_ref,
            )
            .await;
        }

        let dynamic_routing_algorithm = serde_json::to_value(dynamic_routing_algorithm_ref)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("error serializing dynamic_routing_algorithm_ref to JSON Value")?;

        self.merchant_country_code
            .as_ref()
            .map(|country_code| country_code.validate_and_get_country_from_merchant_country_code())
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "Invalid merchant country code".to_string(),
            })?;

        Ok(domain::Profile::from(domain::ProfileSetter {
            profile_id,
            merchant_id: processor.get_account().get_id().clone(),
            profile_name,
            created_at: current_time,
            modified_at: current_time,
            return_url: self
                .return_url
                .map(|return_url| return_url.to_string())
                .or(processor.get_account().return_url.clone()),
            enable_payment_response_hash: self
                .enable_payment_response_hash
                .unwrap_or(processor.get_account().enable_payment_response_hash),
            payment_response_hash_key: Some(payment_response_hash_key),
            redirect_to_merchant_with_http_post: self
                .redirect_to_merchant_with_http_post
                .unwrap_or(processor.get_account().redirect_to_merchant_with_http_post),
            webhook_details: webhook_details.or(processor.get_account().webhook_details.clone()),
            metadata: self.metadata.into_untrusted_inner(),
            routing_algorithm: None,
            intent_fulfillment_time: self
                .intent_fulfillment_time
                .map(i64::from)
                .or(processor.get_account().intent_fulfillment_time)
                .or(Some(common_utils::consts::DEFAULT_INTENT_FULFILLMENT_TIME)),
            frm_routing_algorithm: self
                .frm_routing_algorithm
                .or(processor.get_account().frm_routing_algorithm.clone()),
            #[cfg(feature = "payouts")]
            payout_routing_algorithm: self
                .payout_routing_algorithm
                .or(processor.get_account().payout_routing_algorithm.clone()),
            #[cfg(not(feature = "payouts"))]
            payout_routing_algorithm: None,
            is_recon_enabled: processor.get_account().is_recon_enabled,
            applepay_verified_domains: self.applepay_verified_domains,
            payment_link_config,
            session_expiry: self
                .session_expiry
                .map(i64::from)
                .or(Some(common_utils::consts::DEFAULT_SESSION_EXPIRY)),
            authentication_connector_details: self
                .authentication_connector_details
                .map(ForeignInto::foreign_into),
            payout_link_config,
            is_connector_agnostic_mit_enabled: self.is_connector_agnostic_mit_enabled,
            is_extended_card_info_enabled: None,
            extended_card_info_config: None,
            use_billing_as_payment_method_billing: self
                .use_billing_as_payment_method_billing
                .or(Some(true)),
            collect_shipping_details_from_wallet_connector: self
                .collect_shipping_details_from_wallet_connector
                .or(Some(false)),
            collect_billing_details_from_wallet_connector: self
                .collect_billing_details_from_wallet_connector
                .or(Some(false)),
            outgoing_webhook_custom_http_headers,
            tax_connector_id: self.tax_connector_id,
            is_tax_connector_enabled: self.is_tax_connector_enabled,
            always_collect_billing_details_from_wallet_connector: self
                .always_collect_billing_details_from_wallet_connector,
            always_collect_shipping_details_from_wallet_connector: self
                .always_collect_shipping_details_from_wallet_connector,
            dynamic_routing_algorithm: Some(dynamic_routing_algorithm),
            is_network_tokenization_enabled: self.is_network_tokenization_enabled,
            is_auto_retries_enabled: self.is_auto_retries_enabled.unwrap_or_default(),
            max_auto_retries_enabled: self.max_auto_retries_enabled.map(i16::from),
            always_request_extended_authorization: self.always_request_extended_authorization,
            is_click_to_pay_enabled: self.is_click_to_pay_enabled,
            authentication_product_ids: self.authentication_product_ids,
            card_testing_guard_config,
            card_testing_secret_key: card_testing_secret_key
                .async_lift(|inner| async {
                    domain_types::crypto_operation(
                        &key_manager_state,
                        common_utils::type_name!(domain::Profile),
                        domain_types::CryptoOperation::EncryptOptional(inner),
                        km_types::Identifier::Merchant(
                            processor.get_key_store().merchant_id.clone(),
                        ),
                        key.peek(),
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("error while generating card testing secret key")?,
            is_clear_pan_retries_enabled: self.is_clear_pan_retries_enabled.unwrap_or_default(),
            force_3ds_challenge: self.force_3ds_challenge.unwrap_or_default(),
            is_debit_routing_enabled: self.is_debit_routing_enabled.unwrap_or_default(),
            merchant_business_country: self.merchant_business_country,
            is_iframe_redirection_enabled: self.is_iframe_redirection_enabled,
            is_pre_network_tokenization_enabled: self
                .is_pre_network_tokenization_enabled
                .unwrap_or_default(),
            merchant_category_code: self.merchant_category_code,
            merchant_country_code: self.merchant_country_code,
            dispute_polling_interval: self.dispute_polling_interval,
            is_manual_retry_enabled: self.is_manual_retry_enabled,
            auto_fallback_capture_method: self
                .auto_fallback_capture_method
                .map(common_enums::AutoFallbackCaptureMethod::from),
            always_enable_overcapture: self.always_enable_overcapture,
            external_vault_details: domain::ExternalVaultDetails::try_from((
                self.is_external_vault_enabled,
                self.external_vault_connector_details
                    .map(ForeignFrom::foreign_from),
            ))
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("error while generating external vault details")?,
            billing_processor_id: self.billing_processor_id,
            is_l2_l3_enabled: self.is_l2_l3_enabled.unwrap_or(false),
            network_tokenization_credentials,
            payment_method_blocking: self.payment_method_blocking.map(ForeignInto::foreign_into),
            default_fallback_routing: None,
            surcharge_connector_details: self
                .surcharge_connector_details
                .map(ForeignInto::foreign_into),
        }))
    }

    #[cfg(feature = "v2")]
    async fn create_domain_model_from_request(
        self,
        state: &SessionState,
        key_store: &domain::MerchantKeyStore,
        merchant_id: &id_type::MerchantId,
    ) -> RouterResult<domain::Profile> {
        if let Some(session_expiry) = &self.session_expiry {
            helpers::validate_session_expiry(session_expiry.to_owned())?;
        }

        validate_retry_config_of_trigger_model(
            self.revenue_recovery_trigger_model.unwrap_or_default(),
            self.revenue_recovery_config.is_some(),
        )?;

        // Generate a unique profile id
        // TODO: the profile_id should be generated from the profile_name
        let profile_id = common_utils::generate_profile_id_of_default_length();
        let profile_name = self.profile_name;

        let current_time = date_time::now();

        if let Some(url) = self
            .webhook_details
            .as_ref()
            .and_then(|details| details.webhook_url.as_ref())
            .map(|secret| secret.peek())
        {
            outbound_destination::validate_destination(
                url,
                state.conf.proxy.bypass_proxy_hosts.as_deref(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "webhook_url is not valid".to_string(),
            })?;
        }

        let webhook_details = self.webhook_details.map(ForeignInto::foreign_into);

        let payment_response_hash_key = self
            .payment_response_hash_key
            .unwrap_or(common_utils::crypto::generate_cryptographically_secure_random_string(64));

        let payment_link_config = self.payment_link_config.map(ForeignInto::foreign_into);
        let key_manager_state = state.into();
        let outgoing_webhook_custom_http_headers = self
            .outgoing_webhook_custom_http_headers
            .async_map(|headers| {
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    key_store,
                    headers,
                    type_name!(payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt outgoing webhook custom HTTP headers")?;

        let payout_link_config = self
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

        let card_testing_guard_config = self
            .card_testing_guard_config
            .map(CardTestingGuardConfig::foreign_from)
            .or(Some(CardTestingGuardConfig::default()));

        Ok(domain::Profile::from(domain::ProfileSetter {
            id: profile_id,
            merchant_id: merchant_id.clone(),
            profile_name,
            created_at: current_time,
            modified_at: current_time,
            return_url: self.return_url,
            enable_payment_response_hash: self.enable_payment_response_hash.unwrap_or(true),
            payment_response_hash_key: Some(payment_response_hash_key),
            redirect_to_merchant_with_http_post: self
                .redirect_to_merchant_with_http_post
                .unwrap_or(true),
            webhook_details,
            metadata: self.metadata.into_untrusted_inner(),
            is_recon_enabled: false,
            applepay_verified_domains: self.applepay_verified_domains,
            payment_link_config,
            session_expiry: self
                .session_expiry
                .map(i64::from)
                .or(Some(common_utils::consts::DEFAULT_SESSION_EXPIRY)),
            authentication_connector_details: self
                .authentication_connector_details
                .map(ForeignInto::foreign_into),
            payout_link_config,
            is_connector_agnostic_mit_enabled: self.is_connector_agnostic_mit_enabled,
            is_extended_card_info_enabled: None,
            extended_card_info_config: None,
            use_billing_as_payment_method_billing: self
                .use_billing_as_payment_method_billing
                .or(Some(true)),
            collect_shipping_details_from_wallet_connector: self
                .collect_shipping_details_from_wallet_connector_if_required
                .or(Some(false)),
            collect_billing_details_from_wallet_connector: self
                .collect_billing_details_from_wallet_connector_if_required
                .or(Some(false)),
            outgoing_webhook_custom_http_headers,
            always_collect_billing_details_from_wallet_connector: self
                .always_collect_billing_details_from_wallet_connector,
            always_collect_shipping_details_from_wallet_connector: self
                .always_collect_shipping_details_from_wallet_connector,
            routing_algorithm_id: None,
            frm_routing_algorithm_id: None,
            payout_routing_algorithm_id: None,
            order_fulfillment_time: self
                .order_fulfillment_time
                .map(|order_fulfillment_time| order_fulfillment_time.into_inner())
                .or(Some(common_utils::consts::DEFAULT_ORDER_FULFILLMENT_TIME)),
            order_fulfillment_time_origin: self.order_fulfillment_time_origin,
            default_fallback_routing: None,
            should_collect_cvv_during_payment: None,
            tax_connector_id: self.tax_connector_id,
            is_tax_connector_enabled: self.is_tax_connector_enabled,
            is_network_tokenization_enabled: self.is_network_tokenization_enabled,
            is_click_to_pay_enabled: self.is_click_to_pay_enabled,
            authentication_product_ids: self.authentication_product_ids,
            three_ds_decision_manager_config: None,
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
            is_clear_pan_retries_enabled: self.is_clear_pan_retries_enabled.unwrap_or_default(),
            is_debit_routing_enabled: self.is_debit_routing_enabled.unwrap_or_default(),
            merchant_business_country: self.merchant_business_country,
            revenue_recovery_retry_algorithm_type: None,
            revenue_recovery_retry_algorithm_data: None,
            is_iframe_redirection_enabled: None,
            is_external_vault_enabled: self.is_external_vault_enabled,
            external_vault_connector_details: self
                .external_vault_connector_details
                .map(ForeignInto::foreign_into),
            merchant_category_code: self.merchant_category_code,
            merchant_country_code: self.merchant_country_code,
            split_txns_enabled: self.split_txns_enabled.unwrap_or_default(),
            revenue_recovery_trigger_model: self.revenue_recovery_trigger_model.unwrap_or_default(),
            billing_processor_id: self.billing_processor_id,
            surcharge_connector_details: self
                .surcharge_connector_details
                .map(ForeignInto::foreign_into),
            revenue_recovery_config: self.revenue_recovery_config.map(ForeignInto::foreign_into),
        }))
    }
}

#[cfg(all(feature = "olap", feature = "v1"))]
/// External vault can only be configured on the provider merchant in the Platform setup. Connected
/// merchants share the platform's vault pool and must not configure their own external vault.
fn validate_external_vault_config_for_merchant_account_type(
    merchant_account_type: MerchantAccountType,
    is_external_vault_enabled: Option<common_enums::ExternalVaultEnabled>,
    has_external_vault_connector_details: bool,
) -> RouterResult<()> {
    let is_external_vault_being_configured = matches!(
        is_external_vault_enabled,
        Some(common_enums::ExternalVaultEnabled::Enable)
    ) || has_external_vault_connector_details;
    fp_utils::when(
        is_external_vault_being_configured
            && merchant_account_type == MerchantAccountType::Connected,
        || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message:
                    "External vault can only be configured for platform merchant, not for connected merchants"
                        .to_string(),
            }))
        },
    )
}

#[cfg(all(feature = "olap", feature = "v2"))]
/// External vault can only be configured on the provider merchant in the Platform setup. Connected
/// merchants share the platform's vault pool and must not configure their own external vault.
fn validate_external_vault_config_for_merchant_account_type(
    merchant_account_type: MerchantAccountType,
    is_external_vault_enabled: Option<bool>,
    has_external_vault_connector_details: bool,
) -> RouterResult<()> {
    let is_external_vault_being_configured =
        is_external_vault_enabled == Some(true) || has_external_vault_connector_details;
    fp_utils::when(
        is_external_vault_being_configured
            && merchant_account_type == MerchantAccountType::Connected,
        || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message:
                    "External vault can only be configured for platform merchant, not for connected merchants"
                        .to_string(),
            }))
        },
    )
}

/// Rejects malformed credentials when they are saved. Payments fall back to the card when network
/// tokenization fails, so bad credentials would otherwise go unnoticed.
#[cfg(feature = "v1")]
fn validate_network_tokenization_credentials_format(
    credentials: &admin_types::NetworkTokeizationProviderCredentials,
) -> RouterResult<()> {
    match credentials {
        admin_types::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(
            credentials,
        ) => {
            fp_utils::when(
                credentials.token_service_api_key.is_empty_after_trim(),
                || {
                    Err(report!(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "network_tokenization_credentials.token_service_api_key".into(),
                    }))
                },
            )?;

            fp_utils::when(credentials.key_id.is_empty_after_trim(), || {
                Err(report!(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "network_tokenization_credentials.key_id".into(),
                }))
            })?;

            fp_utils::when(
                credentials
                    .token_service_merchant_id
                    .as_ref()
                    .is_some_and(|merchant_id| merchant_id.is_empty_after_trim()),
                || {
                    Err(report!(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "network_tokenization_credentials.token_service_merchant_id"
                            .into(),
                    }))
                },
            )?;

            jwe::RSA_OAEP_256
                .encrypter_from_pem(credentials.public_key.peek())
                .change_context(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "network_tokenization_credentials.public_key".into(),
                })?;

            jwe::RSA_OAEP_256
                .decrypter_from_pem(credentials.private_key.peek())
                .change_context(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "network_tokenization_credentials.private_key".into(),
                })?;

            Ok(())
        }
        admin_types::NetworkTokeizationProviderCredentials::SubMerchantId(sub_merchant_id) => {
            fp_utils::when(sub_merchant_id.is_empty_after_trim(), || {
                Err(report!(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "network_tokenization_credentials.sub_merchant_id".into(),
                }))
            })
        }
    }
}

/// A connected merchant uses the credentials of its platform merchant, so a sub-merchant ID is all
/// it can have, and no other merchant can have one.
#[cfg(feature = "v1")]
fn validate_network_tokenization_credentials_for_merchant_account_type(
    credentials: &admin_types::NetworkTokeizationProviderCredentials,
    merchant_account_type: MerchantAccountType,
) -> RouterResult<()> {
    match (credentials, merchant_account_type) {
        (
            admin_types::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(_),
            MerchantAccountType::Standard | MerchantAccountType::Platform,
        )
        | (
            admin_types::NetworkTokeizationProviderCredentials::SubMerchantId(_),
            MerchantAccountType::Connected,
        ) => Ok(()),
        (
            admin_types::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(_),
            MerchantAccountType::Connected,
        ) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "network_tokenization_credentials.internal_network_token_service cannot be configured for connected merchants, configure it on the platform merchant".to_string(),
        })),
        (
            admin_types::NetworkTokeizationProviderCredentials::SubMerchantId(_),
            MerchantAccountType::Standard | MerchantAccountType::Platform,
        ) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "network_tokenization_credentials.sub_merchant_id can only be configured for connected merchants".to_string(),
        })),
    }
}

/// Network tokens are created with the credentials of the merchant that owns the saved cards:
/// the platform for a connected merchant, the merchant itself otherwise.
#[cfg(feature = "v1")]
async fn validate_network_tokenization_credentials(
    state: &SessionState,
    merchant_account: &domain::MerchantAccount,
) -> RouterResult<()> {
    let are_credentials_configured = match merchant_account.merchant_account_type {
        MerchantAccountType::Connected => {
            authentication::get_platform_account_and_key_store(state, merchant_account)
                .await?
                .0
                .network_tokenization_credentials
                .is_some()
        }
        MerchantAccountType::Standard | MerchantAccountType::Platform => {
            merchant_account.network_tokenization_credentials.is_some()
        }
    };

    fp_utils::when(!are_credentials_configured, || {
        Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "network_tokenization_credentials must be configured on the merchant account before enabling network tokenization".to_string(),
        }))
    })
}

/// Only the credentials of the merchant account are used, so credentials sent for a profile are
/// rejected instead of being saved and ignored.
#[cfg(feature = "v1")]
fn validate_no_network_tokenization_credentials_on_profile(
    credentials: Option<&admin_types::NetworkTokeizationProviderCredentials>,
) -> RouterResult<()> {
    fp_utils::when(credentials.is_some(), || {
        Err(report!(errors::ApiErrorResponse::PreconditionFailed {
            message: "network_tokenization_credentials are not supported on a profile, configure them on the merchant account".to_string(),
        }))
    })
}

pub async fn create_profile(
    state: SessionState,
    request: api::ProfileCreate,
    processor: domain::Processor,
) -> RouterResponse<api_models::admin::ProfileResponse> {
    #[cfg(feature = "v1")]
    validate_no_network_tokenization_credentials_on_profile(
        request.network_tokenization_credentials.as_ref(),
    )?;

    validate_external_vault_config_for_merchant_account_type(
        processor.get_account().merchant_account_type,
        request.is_external_vault_enabled,
        request.external_vault_connector_details.is_some(),
    )?;

    #[cfg(feature = "v1")]
    if request.is_network_tokenization_enabled {
        validate_network_tokenization_credentials(&state, processor.get_account()).await?;
    }

    #[cfg(feature = "v1")]
    let business_profile = request
        .create_domain_model_from_request(&state, &processor)
        .await?;

    #[cfg(feature = "v2")]
    let business_profile = request
        .create_domain_model_from_request(
            &state,
            processor.get_key_store(),
            processor.get_account().get_id(),
        )
        .await?;

    let profile_id = business_profile.get_id().to_owned();

    let business_profile = state
        .accounts_store
        .insert_business_profile(processor.get_key_store(), business_profile)
        .await
        .to_duplicate_response(errors::ApiErrorResponse::GenericDuplicateError {
            message: format!(
                "Business Profile with the profile_id {} already exists",
                profile_id.get_string_repr()
            ),
        })
        .attach_printable("Failed to insert Business profile because of duplication error")?;

    #[cfg(feature = "v1")]
    if processor.get_account().default_profile.is_some() {
        let unset_default_profile = domain::MerchantAccountUpdate::UnsetDefaultProfile;
        state
            .accounts_store
            .update_merchant(
                processor.get_account().clone(),
                unset_default_profile,
                processor.get_key_store(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    }

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::ProfileResponse::foreign_try_from(business_profile)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to parse business profile details")?,
    ))
}

#[cfg(feature = "olap")]
pub async fn list_profile(
    state: SessionState,
    merchant_id: id_type::MerchantId,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
) -> RouterResponse<Vec<api_models::admin::ProfileResponse>> {
    let db = state.store.as_ref();
    let key_store_master_key = db.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    let profiles = state
        .accounts_store
        .list_profile_by_merchant_id(&key_store, &merchant_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::InternalServerError)?
        .clone();
    let profiles = core_utils::filter_objects_based_on_profile_id_list(profile_id_list, profiles);
    let mut business_profiles = Vec::new();
    for profile in profiles {
        let business_profile = api_models::admin::ProfileResponse::foreign_try_from(profile)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to parse business profile details")?;
        business_profiles.push(business_profile);
    }

    Ok(service_api::ApplicationResponse::Json(business_profiles))
}

pub async fn retrieve_profile(
    state: SessionState,
    profile_id: id_type::ProfileId,
    merchant_id: id_type::MerchantId,
    key_store: domain::MerchantKeyStore,
) -> RouterResponse<api_models::admin::ProfileResponse> {
    let business_profile = state
        .accounts_store
        .find_business_profile_by_merchant_id_profile_id(&key_store, &merchant_id, &profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    // Cache hits must preserve the same ownership constraint as the database query.
    match business_profile {
        business_profile if business_profile.merchant_id == merchant_id => {
            Ok(service_api::ApplicationResponse::Json(
                api_models::admin::ProfileResponse::foreign_try_from(business_profile)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to parse business profile details")?,
            ))
        }
        _ => Err(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        }
        .into()),
    }
}

pub async fn delete_profile(
    state: SessionState,
    profile_id: id_type::ProfileId,
    merchant_id: &id_type::MerchantId,
) -> RouterResponse<bool> {
    let delete_result = state
        .accounts_store
        .delete_profile_by_profile_id_merchant_id(&profile_id, merchant_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    Ok(service_api::ApplicationResponse::Json(delete_result))
}

#[cfg(feature = "olap")]
#[async_trait::async_trait]
trait ProfileUpdateBridge {
    async fn get_update_profile_object(
        self,
        state: &SessionState,
        key_store: &domain::MerchantKeyStore,
        business_profile: &domain::Profile,
    ) -> RouterResult<domain::ProfileUpdate>;
}

#[cfg(all(feature = "olap", feature = "v1"))]
#[async_trait::async_trait]
impl ProfileUpdateBridge for api::ProfileUpdate {
    async fn get_update_profile_object(
        self,
        state: &SessionState,
        key_store: &domain::MerchantKeyStore,
        business_profile: &domain::Profile,
    ) -> RouterResult<domain::ProfileUpdate> {
        if let Some(session_expiry) = &self.session_expiry {
            helpers::validate_session_expiry(session_expiry.to_owned())?;
        }

        if let Some(intent_fulfillment_expiry) = self.intent_fulfillment_time {
            helpers::validate_intent_fulfillment_expiry(intent_fulfillment_expiry)?;
        }

        if let Some(url) = self
            .webhook_details
            .as_ref()
            .and_then(|details| details.webhook_url.as_ref())
            .map(|secret| secret.peek())
        {
            outbound_destination::validate_destination(
                url,
                state.conf.proxy.bypass_proxy_hosts.as_deref(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "webhook_url is not valid".to_string(),
            })?;
        }

        let webhook_details = self
            .webhook_details
            .map(|webhook_details| {
                let webhook_details =
                    api_models::admin::WebhookDetailsResponse::from(webhook_details);
                let existing_webhook_details = business_profile
                    .webhook_details
                    .clone()
                    .map(api_models::admin::WebhookDetailsResponse::foreign_from);

                match existing_webhook_details {
                    Some(existing_details) => existing_details.merge(webhook_details),
                    None => webhook_details,
                }
            })
            .map(ForeignInto::foreign_into);

        if let Some(ref routing_algorithm) = self.routing_algorithm {
            let _: api_models::routing::StaticRoutingAlgorithm = routing_algorithm
                .clone()
                .parse_value("RoutingAlgorithm")
                .change_context(errors::ApiErrorResponse::InvalidDataValue {
                    field_name: "routing_algorithm".into(),
                })
                .attach_printable("Invalid routing algorithm given")?;
        }

        let payment_link_config = self
            .payment_link_config
            .map(|payment_link_conf| match payment_link_conf.validate() {
                Ok(_) => Ok(payment_link_conf.foreign_into()),
                Err(e) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: e.to_string()
                })),
            })
            .transpose()?;

        let extended_card_info_config = self
            .extended_card_info_config
            .as_ref()
            .map(|config| {
                config.encode_to_value().change_context(
                    errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "extended_card_info_config".into(),
                    },
                )
            })
            .transpose()?
            .map(Secret::new);
        let key_manager_state = state.into();
        let outgoing_webhook_custom_http_headers = self
            .outgoing_webhook_custom_http_headers
            .async_map(|headers| {
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    key_store,
                    headers,
                    type_name!(payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt outgoing webhook custom HTTP headers")?;

        let network_tokenization_credentials = self
            .network_tokenization_credentials
            .async_map(|value| cards::create_encrypted_data(&key_manager_state, key_store, value))
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt network_tokenization_credentials")?;

        let payout_link_config = self
            .payout_link_config
            .map(|payout_conf| match payout_conf.config.validate() {
                Ok(_) => Ok(payout_conf.foreign_into()),
                Err(e) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: e.to_string()
                })),
            })
            .transpose()?;

        let key = key_store.key.clone().into_inner();
        let key_manager_state = state.into();

        let card_testing_secret_key = match business_profile.card_testing_secret_key {
            Some(_) => None,
            None => {
                let card_testing_secret_key = Some(Secret::new(utils::generate_id(
                    consts::FINGERPRINT_SECRET_LENGTH,
                    "fs",
                )));

                card_testing_secret_key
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
                    .attach_printable("error while generating card testing secret key")?
            }
        };

        let dynamic_routing_algo_ref = if self.is_debit_routing_enabled == Some(true) {
            let mut dynamic_routing_algo_ref: routing_types::DynamicRoutingAlgorithmRef =
                business_profile
                    .dynamic_routing_algorithm
                    .clone()
                    .map(|val| val.parse_value("DynamicRoutingAlgorithmRef"))
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "unable to deserialize dynamic routing algorithm ref from business profile",
                    )?
                    .unwrap_or_default();

            routing::helpers::create_merchant_in_decision_engine_if_not_exists(
                state,
                business_profile.get_id(),
                &mut dynamic_routing_algo_ref,
            )
            .await;

            let dynamic_routing_algo_ref_value = serde_json::to_value(dynamic_routing_algo_ref)
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "error serializing dynamic_routing_algorithm_ref to JSON Value",
                )?;

            Some(dynamic_routing_algo_ref_value)
        } else {
            self.dynamic_routing_algorithm
        };

        self.merchant_country_code
            .as_ref()
            .map(|country_code| country_code.validate_and_get_country_from_merchant_country_code())
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "Invalid merchant country code".to_string(),
            })?;

        Ok(domain::ProfileUpdate::Update(Box::new(
            domain::ProfileGeneralUpdate {
                profile_name: self.profile_name,
                return_url: self.return_url.map(|return_url| return_url.to_string()),
                enable_payment_response_hash: self.enable_payment_response_hash,
                payment_response_hash_key: self.payment_response_hash_key,
                redirect_to_merchant_with_http_post: self.redirect_to_merchant_with_http_post,
                webhook_details,
                metadata: self.metadata.into_untrusted_inner(),
                routing_algorithm: self.routing_algorithm,
                intent_fulfillment_time: self.intent_fulfillment_time.map(i64::from),
                frm_routing_algorithm: self.frm_routing_algorithm,
                #[cfg(feature = "payouts")]
                payout_routing_algorithm: self.payout_routing_algorithm,
                #[cfg(not(feature = "payouts"))]
                payout_routing_algorithm: None,
                applepay_verified_domains: self.applepay_verified_domains,
                payment_link_config,
                session_expiry: self.session_expiry.map(i64::from),
                authentication_connector_details: self
                    .authentication_connector_details
                    .map(ForeignInto::foreign_into),
                payout_link_config,
                extended_card_info_config,
                use_billing_as_payment_method_billing: self.use_billing_as_payment_method_billing,
                collect_shipping_details_from_wallet_connector: self
                    .collect_shipping_details_from_wallet_connector,
                collect_billing_details_from_wallet_connector: self
                    .collect_billing_details_from_wallet_connector,
                is_connector_agnostic_mit_enabled: self.is_connector_agnostic_mit_enabled,
                outgoing_webhook_custom_http_headers,
                always_collect_billing_details_from_wallet_connector: self
                    .always_collect_billing_details_from_wallet_connector,
                always_collect_shipping_details_from_wallet_connector: self
                    .always_collect_shipping_details_from_wallet_connector,
                always_request_extended_authorization: self.always_request_extended_authorization,
                tax_connector_id: self.tax_connector_id,
                is_tax_connector_enabled: self.is_tax_connector_enabled,
                dynamic_routing_algorithm: dynamic_routing_algo_ref,
                is_network_tokenization_enabled: self.is_network_tokenization_enabled,
                is_auto_retries_enabled: self.is_auto_retries_enabled,
                max_auto_retries_enabled: self.max_auto_retries_enabled.map(i16::from),
                is_click_to_pay_enabled: self.is_click_to_pay_enabled,
                authentication_product_ids: self.authentication_product_ids,
                card_testing_guard_config: self
                    .card_testing_guard_config
                    .map(ForeignInto::foreign_into),
                card_testing_secret_key,
                is_clear_pan_retries_enabled: self.is_clear_pan_retries_enabled,
                force_3ds_challenge: self.force_3ds_challenge,
                is_debit_routing_enabled: self.is_debit_routing_enabled,
                merchant_business_country: self.merchant_business_country,
                is_iframe_redirection_enabled: self.is_iframe_redirection_enabled,
                is_pre_network_tokenization_enabled: self.is_pre_network_tokenization_enabled,
                merchant_category_code: self.merchant_category_code,
                merchant_country_code: self.merchant_country_code,
                dispute_polling_interval: self.dispute_polling_interval,
                is_manual_retry_enabled: self.is_manual_retry_enabled,
                auto_fallback_capture_method: self
                    .auto_fallback_capture_method
                    .map(common_enums::AutoFallbackCaptureMethod::from),
                always_enable_overcapture: self.always_enable_overcapture,
                is_external_vault_enabled: self.is_external_vault_enabled,
                external_vault_connector_details: self
                    .external_vault_connector_details
                    .map(ForeignInto::foreign_into),
                billing_processor_id: self.billing_processor_id,
                is_l2_l3_enabled: self.is_l2_l3_enabled,
                network_tokenization_credentials,
                payment_method_blocking: self
                    .payment_method_blocking
                    .map(ForeignInto::foreign_into),
                surcharge_connector_details: self
                    .surcharge_connector_details
                    .map(ForeignInto::foreign_into),
            },
        )))
    }
}

/// A profile that follows external triggers has no billing connector account to hold its retry
/// limits, so they have to be on the profile.
#[cfg(feature = "v2")]
fn validate_retry_config_of_trigger_model(
    trigger_model: common_enums::RevenueRecoveryTriggerModel,
    has_retry_config: bool,
) -> RouterResult<()> {
    utils::when(
        trigger_model == common_enums::RevenueRecoveryTriggerModel::ExternalTriggers
            && !has_retry_config,
        || {
            Err(report!(errors::ApiErrorResponse::MissingRequiredField {
                field_name: "revenue_recovery_config".into(),
            }))
        },
    )
}

#[cfg(all(feature = "olap", feature = "v2"))]
#[async_trait::async_trait]
impl ProfileUpdateBridge for api::ProfileUpdate {
    async fn get_update_profile_object(
        self,
        state: &SessionState,
        key_store: &domain::MerchantKeyStore,
        business_profile: &domain::Profile,
    ) -> RouterResult<domain::ProfileUpdate> {
        if let Some(session_expiry) = &self.session_expiry {
            helpers::validate_session_expiry(session_expiry.to_owned())?;
        }

        validate_retry_config_of_trigger_model(
            self.revenue_recovery_trigger_model
                .unwrap_or(business_profile.revenue_recovery_trigger_model),
            self.revenue_recovery_config.is_some()
                || business_profile.revenue_recovery_config.is_some(),
        )?;

        if let Some(url) = self
            .webhook_details
            .as_ref()
            .and_then(|details| details.webhook_url.as_ref())
            .map(|secret| secret.peek())
        {
            outbound_destination::validate_destination(
                url,
                state.conf.proxy.bypass_proxy_hosts.as_deref(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "webhook_url is not valid".to_string(),
            })?;
        }

        let webhook_details = self.webhook_details.map(ForeignInto::foreign_into);

        let payment_link_config = self
            .payment_link_config
            .map(|payment_link_conf| match payment_link_conf.validate() {
                Ok(_) => Ok(payment_link_conf.foreign_into()),
                Err(e) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: e.to_string()
                })),
            })
            .transpose()?;

        let extended_card_info_config = self
            .extended_card_info_config
            .as_ref()
            .map(|config| {
                config.encode_to_value().change_context(
                    errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "extended_card_info_config".into(),
                    },
                )
            })
            .transpose()?
            .map(Secret::new);
        let key_manager_state = state.into();
        let outgoing_webhook_custom_http_headers = self
            .outgoing_webhook_custom_http_headers
            .async_map(|headers| {
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    key_store,
                    headers,
                    type_name!(payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt outgoing webhook custom HTTP headers")?;

        let payout_link_config = self
            .payout_link_config
            .map(|payout_conf| match payout_conf.config.validate() {
                Ok(_) => Ok(payout_conf.foreign_into()),
                Err(e) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: e.to_string()
                })),
            })
            .transpose()?;

        let key = key_store.key.clone().into_inner();
        let key_manager_state = state.into();

        let card_testing_secret_key = match business_profile.card_testing_secret_key {
            Some(_) => None,
            None => {
                let card_testing_secret_key = Some(Secret::new(utils::generate_id(
                    consts::FINGERPRINT_SECRET_LENGTH,
                    "fs",
                )));

                card_testing_secret_key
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
                    .attach_printable("error while generating card testing secret key")?
            }
        };

        let revenue_recovery_retry_algorithm_type = self.revenue_recovery_retry_algorithm_type;

        Ok(domain::ProfileUpdate::Update(Box::new(
            domain::ProfileGeneralUpdate {
                profile_name: self.profile_name,
                return_url: self.return_url,
                enable_payment_response_hash: self.enable_payment_response_hash,
                payment_response_hash_key: self.payment_response_hash_key,
                redirect_to_merchant_with_http_post: self.redirect_to_merchant_with_http_post,
                webhook_details,
                metadata: self.metadata.into_untrusted_inner(),
                applepay_verified_domains: self.applepay_verified_domains,
                payment_link_config,
                session_expiry: self.session_expiry.map(i64::from),
                authentication_connector_details: self
                    .authentication_connector_details
                    .map(ForeignInto::foreign_into),
                payout_link_config,
                extended_card_info_config,
                use_billing_as_payment_method_billing: self.use_billing_as_payment_method_billing,
                collect_shipping_details_from_wallet_connector: self
                    .collect_shipping_details_from_wallet_connector_if_required,
                collect_billing_details_from_wallet_connector: self
                    .collect_billing_details_from_wallet_connector_if_required,
                is_connector_agnostic_mit_enabled: self.is_connector_agnostic_mit_enabled,
                outgoing_webhook_custom_http_headers,
                order_fulfillment_time: self
                    .order_fulfillment_time
                    .map(|order_fulfillment_time| order_fulfillment_time.into_inner()),
                order_fulfillment_time_origin: self.order_fulfillment_time_origin,
                always_collect_billing_details_from_wallet_connector: self
                    .always_collect_billing_details_from_wallet_connector,
                always_collect_shipping_details_from_wallet_connector: self
                    .always_collect_shipping_details_from_wallet_connector,
                is_network_tokenization_enabled: self.is_network_tokenization_enabled,
                is_click_to_pay_enabled: self.is_click_to_pay_enabled,
                authentication_product_ids: self.authentication_product_ids,
                three_ds_decision_manager_config: None,
                card_testing_guard_config: self
                    .card_testing_guard_config
                    .map(ForeignInto::foreign_into),
                card_testing_secret_key,
                is_debit_routing_enabled: self.is_debit_routing_enabled,
                merchant_business_country: self.merchant_business_country,
                is_iframe_redirection_enabled: None,
                is_external_vault_enabled: self.is_external_vault_enabled,
                external_vault_connector_details: self
                    .external_vault_connector_details
                    .map(ForeignInto::foreign_into),
                merchant_category_code: self.merchant_category_code,
                merchant_country_code: self.merchant_country_code,
                revenue_recovery_retry_algorithm_type,
                split_txns_enabled: self.split_txns_enabled,
                revenue_recovery_trigger_model: self.revenue_recovery_trigger_model,
                billing_processor_id: self.billing_processor_id,
                surcharge_connector_details: self
                    .surcharge_connector_details
                    .map(ForeignInto::foreign_into),
                revenue_recovery_config: self
                    .revenue_recovery_config
                    .map(ForeignInto::foreign_into),
            },
        )))
    }
}

#[cfg(feature = "olap")]
pub async fn update_profile(
    state: SessionState,
    profile_id: &id_type::ProfileId,
    merchant_id: id_type::MerchantId,
    key_store: domain::MerchantKeyStore,
    request: api::ProfileUpdate,
    provider_merchant_id: Option<hyperswitch_domain_models::platform::ProviderMerchantId>,
) -> RouterResponse<api::ProfileResponse> {
    #[cfg(feature = "v1")]
    validate_no_network_tokenization_credentials_on_profile(
        request.network_tokenization_credentials.as_ref(),
    )?;

    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    validate_external_vault_config_for_merchant_account_type(
        merchant_account.merchant_account_type,
        request.is_external_vault_enabled,
        request.external_vault_connector_details.is_some(),
    )?;

    let business_profile = state
        .accounts_store
        .find_business_profile_by_merchant_id_profile_id(&key_store, &merchant_id, profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    // Only checked when it is being turned on, so that profiles which already have it enabled can
    // still be updated.
    #[cfg(feature = "v1")]
    if request.is_network_tokenization_enabled == Some(true)
        && !business_profile.is_network_tokenization_enabled
    {
        validate_network_tokenization_credentials(&state, &merchant_account).await?;
    }

    // DE-cut-over profiles manage routing via the routing APIs; direct writes would diverge the engines.
    #[cfg(feature = "v1")]
    if request.routing_algorithm.is_some() || request.payout_routing_algorithm.is_some() {
        // The provider merchant is a real superposition dimension and differs from the
        // processor under connected-account auth, so it must match what the routing and
        // payment paths resolve; fall back to the auth merchant only when unavailable.
        let dimensions = crate::core::configs::dimension_state::Dimensions::new()
            .with_processor_merchant_id(
                hyperswitch_domain_models::platform::ProcessorMerchantId::from(merchant_id.clone()),
            )
            .with_provider_merchant_id(provider_merchant_id.unwrap_or_else(|| {
                hyperswitch_domain_models::platform::ProviderMerchantId::new(merchant_id.clone())
            }))
            .with_profile_id(profile_id.clone());
        if crate::core::payments::routing::utils::is_decision_engine_routing_effective(
            &state,
            &dimensions,
        )
        .await
        {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "routing_algorithm cannot be set directly for a profile routed by the Decision Engine; use the routing APIs".to_string(),
            }
            .into());
        }
    }

    let profile_update = request
        .get_update_profile_object(&state, &key_store, &business_profile)
        .await?;

    let updated_business_profile = state
        .accounts_store
        .update_profile_by_profile_id(&key_store, business_profile, profile_update)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    Ok(service_api::ApplicationResponse::Json(
        api_models::admin::ProfileResponse::foreign_try_from(updated_business_profile)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to parse business profile details")?,
    ))
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug)]
pub struct ProfileWrapper {
    pub profile: domain::Profile,
}

#[cfg(feature = "v2")]
impl ProfileWrapper {
    pub fn new(profile: domain::Profile) -> Self {
        Self { profile }
    }
    fn get_routing_config_cache_key(self) -> storage_impl::redis::cache::CacheKind<'static> {
        let merchant_id = self.profile.merchant_id.clone();

        let profile_id = self.profile.get_id().to_owned();

        storage_impl::redis::cache::CacheKind::Routing(
            format!(
                "routing_config_{}_{}",
                merchant_id.get_string_repr(),
                profile_id.get_string_repr()
            )
            .into(),
        )
    }

    pub async fn update_profile_and_invalidate_routing_config_for_active_algorithm_id_update(
        self,
        state: &SessionState,
        key_manager_state: &KeyManagerState,
        merchant_key_store: &domain::MerchantKeyStore,
        algorithm_id: id_type::RoutingId,
        transaction_type: &storage::enums::TransactionType,
    ) -> RouterResult<()> {
        let db = state.store.as_ref();
        let routing_cache_key = self.clone().get_routing_config_cache_key();

        let (routing_algorithm_id, payout_routing_algorithm_id) = match transaction_type {
            storage::enums::TransactionType::Payment => (Some(algorithm_id), None),
            #[cfg(feature = "payouts")]
            storage::enums::TransactionType::Payout => (None, Some(algorithm_id)),
            //TODO: Handle ThreeDsAuthentication Transaction Type for Three DS Decision Rule Algorithm configuration
            storage::enums::TransactionType::ThreeDsAuthentication => todo!(),
        };

        let profile_update = domain::ProfileUpdate::RoutingAlgorithmUpdate {
            routing_algorithm_id,
            payout_routing_algorithm_id,
        };

        let profile = self.profile;

        state
            .accounts_store
            .update_profile_by_profile_id(merchant_key_store, profile, profile_update)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update routing algorithm ref in business profile")?;

        storage_impl::redis::cache::redact_from_redis_and_publish(db, [routing_cache_key])
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to invalidate routing cache")?;
        Ok(())
    }

    pub fn get_routing_algorithm_id<'a>(
        &'a self,
        transaction_data: &'a routing::TransactionData<'_>,
    ) -> Option<id_type::RoutingId> {
        match transaction_data {
            routing::TransactionData::Payment(_) => self.profile.routing_algorithm_id.clone(),
            #[cfg(feature = "payouts")]
            routing::TransactionData::Payout(_) => self.profile.payout_routing_algorithm_id.clone(),
        }
    }
    pub fn get_default_fallback_list_of_connector_under_profile(
        &self,
    ) -> RouterResult<Vec<routing_types::RoutableConnectorChoice>> {
        let fallback_connectors =
            if let Some(default_fallback_routing) = self.profile.default_fallback_routing.clone() {
                default_fallback_routing
                    .expose()
                    .parse_value::<Vec<routing_types::RoutableConnectorChoice>>(
                        "Vec<RoutableConnectorChoice>",
                    )
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Business Profile default config has invalid structure")?
            } else {
                Vec::new()
            };
        Ok(fallback_connectors)
    }
    pub fn get_default_routing_configs_from_profile(
        &self,
    ) -> RouterResult<routing_types::ProfileDefaultRoutingConfig> {
        let profile_id = self.profile.get_id().to_owned();
        let connectors = self.get_default_fallback_list_of_connector_under_profile()?;

        Ok(routing_types::ProfileDefaultRoutingConfig {
            profile_id,
            connectors,
        })
    }

    pub async fn update_default_fallback_routing_of_connectors_under_profile(
        self,
        db: &dyn AccountsStorageInterface,
        updated_config: &Vec<routing_types::RoutableConnectorChoice>,
        key_manager_state: &KeyManagerState,
        merchant_key_store: &domain::MerchantKeyStore,
    ) -> RouterResult<()> {
        let default_fallback_routing = Secret::from(
            updated_config
                .encode_to_value()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to convert routing ref to value")?,
        );
        let profile_update = domain::ProfileUpdate::DefaultRoutingFallbackUpdate {
            default_fallback_routing: Some(default_fallback_routing),
        };

        db.update_profile_by_profile_id(merchant_key_store, self.profile, profile_update)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update routing algorithm ref in business profile")?;
        Ok(())
    }
    pub async fn update_revenue_recovery_algorithm_under_profile(
        self,
        db: &dyn AccountsStorageInterface,
        key_manager_state: &KeyManagerState,
        merchant_key_store: &domain::MerchantKeyStore,
        revenue_recovery_retry_algorithm_type: common_enums::RevenueRecoveryAlgorithmType,
    ) -> RouterResult<()> {
        let recovery_algorithm_data =
            diesel_models::business_profile::RevenueRecoveryAlgorithmData {
                monitoring_configured_timestamp: date_time::now(),
            };
        let profile_update = domain::ProfileUpdate::RevenueRecoveryAlgorithmUpdate {
            revenue_recovery_retry_algorithm_type,
            revenue_recovery_retry_algorithm_data: Some(recovery_algorithm_data),
        };

        db.update_profile_by_profile_id(merchant_key_store, self.profile, profile_update)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "Failed to update revenue recovery retry algorithm in business profile",
            )?;
        Ok(())
    }
}

pub async fn extended_card_info_toggle(
    state: SessionState,
    merchant_id: &id_type::MerchantId,
    profile_id: &id_type::ProfileId,
    ext_card_info_choice: admin_types::ExtendedCardInfoChoice,
) -> RouterResponse<admin_types::ExtendedCardInfoChoice> {
    let key_store_master_key = state.store.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the key store by merchant_id")?;

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(&key_store, profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    if business_profile.is_extended_card_info_enabled.is_none()
        || business_profile
            .is_extended_card_info_enabled
            .is_some_and(|existing_config| existing_config != ext_card_info_choice.enabled)
    {
        let profile_update = domain::ProfileUpdate::ExtendedCardInfoUpdate {
            is_extended_card_info_enabled: ext_card_info_choice.enabled,
        };

        state
            .accounts_store
            .update_profile_by_profile_id(&key_store, business_profile, profile_update)
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })?;
    }

    Ok(service_api::ApplicationResponse::Json(ext_card_info_choice))
}

pub async fn connector_agnostic_mit_toggle(
    state: SessionState,
    processor: domain::Processor,
    merchant_id: &id_type::MerchantId,
    profile_id: &id_type::ProfileId,
    connector_agnostic_mit_choice: admin_types::ConnectorAgnosticMitChoice,
) -> RouterResponse<admin_types::ConnectorAgnosticMitChoice> {
    match processor.get_account().get_id() {
        processor_merchant_id if processor_merchant_id == merchant_id => {
            let key_store = processor.get_key_store();

            let business_profile = state
                .accounts_store
                .find_business_profile_by_merchant_id_profile_id(key_store, merchant_id, profile_id)
                .await
                .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                    id: profile_id.get_string_repr().to_owned(),
                })?;

            if business_profile.merchant_id != *merchant_id {
                Err(errors::ApiErrorResponse::AccessForbidden {
                    resource: profile_id.get_string_repr().to_owned(),
                })?
            }

            if business_profile.is_connector_agnostic_mit_enabled
                != Some(connector_agnostic_mit_choice.enabled)
            {
                let profile_update = domain::ProfileUpdate::ConnectorAgnosticMitUpdate {
                    is_connector_agnostic_mit_enabled: connector_agnostic_mit_choice.enabled,
                };

                state
                    .accounts_store
                    .update_profile_by_profile_id(key_store, business_profile, profile_update)
                    .await
                    .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                        id: profile_id.get_string_repr().to_owned(),
                    })?;
            }

            Ok(service_api::ApplicationResponse::Json(
                connector_agnostic_mit_choice,
            ))
        }
        _ => Err(errors::ApiErrorResponse::AccessForbidden {
            resource: profile_id.get_string_repr().to_owned(),
        }
        .into()),
    }
}

pub async fn transfer_key_store_to_key_manager(
    state: SessionState,
    req: admin_types::MerchantKeyTransferRequest,
) -> RouterResponse<admin_types::TransferKeyResponse> {
    let resp = transfer_encryption_key(&state, req).await?;

    Ok(service_api::ApplicationResponse::Json(
        admin_types::TransferKeyResponse {
            total_transferred: resp,
        },
    ))
}

async fn process_open_banking_connectors(
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    auth: &types::ConnectorAuthType,
    connector_type: &api_enums::ConnectorType,
    connector: &api_enums::Connector,
    additional_merchant_data: types::AdditionalMerchantData,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<types::MerchantRecipientData> {
    let new_merchant_data = match additional_merchant_data {
        types::AdditionalMerchantData::OpenBankingRecipientData(merchant_data) => {
            if connector_type != &api_enums::ConnectorType::PaymentProcessor {
                return Err(errors::ApiErrorResponse::InvalidConnectorConfiguration {
                    config:
                        "OpenBanking connector for Payment Initiation should be a payment processor"
                            .to_string(),
                }
                .into());
            }
            match &merchant_data {
                types::MerchantRecipientData::AccountData(acc_data) => {
                    core_utils::validate_bank_account_data(acc_data)?;

                    let connector_name = api_enums::Connector::to_string(connector);

                    let recipient_creation_not_supported = state
                        .conf
                        .locker_based_open_banking_connectors
                        .connector_list
                        .contains(connector_name.as_str());
                    let recipient_id = if recipient_creation_not_supported {
                        locker_recipient_create_call(state, merchant_id, acc_data, key_store).await
                    } else {
                        connector_recipient_create_call(
                            state,
                            merchant_id,
                            connector_name,
                            auth,
                            acc_data,
                        )
                        .await
                    }
                    .attach_printable("failed to get recipient_id")?;

                    let conn_recipient_id = if recipient_creation_not_supported {
                        Some(types::RecipientIdType::LockerId(Secret::new(recipient_id)))
                    } else {
                        Some(types::RecipientIdType::ConnectorId(Secret::new(
                            recipient_id,
                        )))
                    };

                    let account_data = match &acc_data {
                        types::MerchantAccountData::Iban { iban, name, .. } => {
                            types::MerchantAccountData::Iban {
                                iban: iban.clone(),
                                name: name.clone(),
                                connector_recipient_id: conn_recipient_id.clone(),
                            }
                        }
                        types::MerchantAccountData::Bacs {
                            account_number,
                            sort_code,
                            name,
                            ..
                        } => types::MerchantAccountData::Bacs {
                            account_number: account_number.clone(),
                            sort_code: sort_code.clone(),
                            name: name.clone(),
                            connector_recipient_id: conn_recipient_id.clone(),
                        },
                        types::MerchantAccountData::FasterPayments {
                            account_number,
                            sort_code,
                            name,
                            ..
                        } => types::MerchantAccountData::FasterPayments {
                            account_number: account_number.clone(),
                            sort_code: sort_code.clone(),
                            name: name.clone(),
                            connector_recipient_id: conn_recipient_id.clone(),
                        },
                        types::MerchantAccountData::Sepa { iban, name, .. } => {
                            types::MerchantAccountData::Sepa {
                                iban: iban.clone(),
                                name: name.clone(),
                                connector_recipient_id: conn_recipient_id.clone(),
                            }
                        }
                        types::MerchantAccountData::SepaInstant { iban, name, .. } => {
                            types::MerchantAccountData::SepaInstant {
                                iban: iban.clone(),
                                name: name.clone(),
                                connector_recipient_id: conn_recipient_id.clone(),
                            }
                        }
                        types::MerchantAccountData::Elixir {
                            account_number,
                            iban,
                            name,
                            ..
                        } => types::MerchantAccountData::Elixir {
                            account_number: account_number.clone(),
                            iban: iban.clone(),
                            name: name.clone(),
                            connector_recipient_id: conn_recipient_id.clone(),
                        },
                        types::MerchantAccountData::Bankgiro { number, name, .. } => {
                            types::MerchantAccountData::Bankgiro {
                                number: number.clone(),
                                name: name.clone(),
                                connector_recipient_id: conn_recipient_id.clone(),
                            }
                        }
                        types::MerchantAccountData::Plusgiro { number, name, .. } => {
                            types::MerchantAccountData::Plusgiro {
                                number: number.clone(),
                                name: name.clone(),
                                connector_recipient_id: conn_recipient_id.clone(),
                            }
                        }
                    };

                    types::MerchantRecipientData::AccountData(account_data)
                }
                _ => merchant_data.clone(),
            }
        }
    };

    Ok(new_merchant_data)
}

async fn connector_recipient_create_call(
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    connector_name: String,
    auth: &types::ConnectorAuthType,
    data: &types::MerchantAccountData,
) -> RouterResult<String> {
    let connector = pm_auth_types::api::PaymentAuthConnectorData::get_connector_by_name(
        connector_name.as_str(),
    )?;

    let auth = pm_auth_types::ConnectorAuthType::foreign_try_from(auth.clone())
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while converting ConnectorAuthType")?;

    let connector_integration: pm_auth_types::api::BoxedConnectorIntegration<
        '_,
        pm_auth_types::api::auth_service::RecipientCreate,
        pm_auth_types::RecipientCreateRequest,
        pm_auth_types::RecipientCreateResponse,
    > = connector.connector.get_connector_integration();

    let req = pm_auth_types::RecipientCreateRequest::from(data);
    let router_data = pm_auth_types::RecipientCreateRouterData {
        flow: std::marker::PhantomData,
        merchant_id: Some(merchant_id.to_owned()),
        connector: Some(connector_name),
        request: req,
        response: Err(pm_auth_types::ErrorResponse {
            status_code: http::StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
            code: consts::NO_ERROR_CODE.to_string(),
            message: consts::UNSUPPORTED_ERROR_MESSAGE.to_string(),
            reason: None,
        }),
        connector_http_status_code: None,
        connector_auth_type: auth,
    };

    let resp = payment_initiation_service::execute_connector_processing_step(
        state,
        connector_integration,
        &router_data,
        &connector.connector_name,
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed while calling recipient create connector api")?;

    let recipient_create_resp =
        resp.response
            .map_err(|err| errors::ApiErrorResponse::ExternalConnectorError {
                code: err.code,
                message: err.message,
                connector: connector.connector_name.to_string(),
                status_code: err.status_code,
                reason: err.reason,
            })?;

    let recipient_id = recipient_create_resp.recipient_id;

    Ok(recipient_id)
}
async fn locker_recipient_create_call(
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    data: &types::MerchantAccountData,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<String> {
    let key_manager_state = &state.into();
    let key = key_store.key.get_inner().peek();
    let identifier = km_types::Identifier::Merchant(key_store.merchant_id.clone());

    let data_json = serde_json::to_string(data)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize MerchantAccountData to JSON")?;

    let encrypted_data = domain_types::crypto_operation(
        key_manager_state,
        type_name!(payment_method::PaymentMethod),
        domain_types::CryptoOperation::Encrypt(
            Secret::<String, hyperswitch_masking::WithType>::new(data_json),
        ),
        identifier,
        key,
    )
    .await
    .and_then(|val| val.try_into_operation())
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to encrypt merchant account data")?;

    let enc_data = hex::encode(encrypted_data.into_encrypted().expose());
    let merchant_id_string = merchant_id.get_string_repr().to_owned();

    let cust_id = id_type::CustomerId::try_from(std::borrow::Cow::from(merchant_id_string))
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to convert to CustomerId")?;

    let payload = transformers::StoreLockerReq::LockerGeneric(transformers::StoreGenericReq {
        merchant_id: merchant_id.to_owned(),
        merchant_customer_id: cust_id.clone(),
        enc_data,
        ttl: state.conf.locker.ttl_for_storage_in_secs,
    });

    let store_resp = cards::add_card_to_vault(state, &payload, &cust_id)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to encrypt merchant bank account data")?;

    Ok(store_resp.card_reference)
}

impl From<&types::MerchantAccountData> for pm_auth_types::RecipientCreateRequest {
    fn from(data: &types::MerchantAccountData) -> Self {
        let (name, account_data) = match data {
            types::MerchantAccountData::Iban { iban, name, .. } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::Iban(iban.clone()),
            ),
            types::MerchantAccountData::Bacs {
                account_number,
                sort_code,
                name,
                ..
            } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::Bacs {
                    sort_code: sort_code.clone(),
                    account_number: account_number.clone(),
                },
            ),
            types::MerchantAccountData::FasterPayments {
                account_number,
                sort_code,
                name,
                ..
            } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::FasterPayments {
                    sort_code: sort_code.clone(),
                    account_number: account_number.clone(),
                },
            ),
            types::MerchantAccountData::Sepa { iban, name, .. } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::Sepa(iban.clone()),
            ),
            types::MerchantAccountData::SepaInstant { iban, name, .. } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::SepaInstant(iban.clone()),
            ),
            types::MerchantAccountData::Elixir {
                account_number,
                iban,
                name,
                ..
            } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::Elixir {
                    account_number: account_number.clone(),
                    iban: iban.clone(),
                },
            ),
            types::MerchantAccountData::Bankgiro { number, name, .. } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::Bankgiro(number.clone()),
            ),
            types::MerchantAccountData::Plusgiro { number, name, .. } => (
                name.clone(),
                pm_auth_types::RecipientAccountData::Plusgiro(number.clone()),
            ),
        };

        Self {
            name,
            account_data,
            address: None,
        }
    }
}

#[cfg(all(test, feature = "v1"))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn test_validate_network_tokenization_credentials_format() {
        let key_pair = openssl::rsa::Rsa::generate(2048).unwrap();
        let public_key = String::from_utf8(key_pair.public_key_to_pem().unwrap()).unwrap();
        let private_key = String::from_utf8(key_pair.private_key_to_pem().unwrap()).unwrap();

        let is_valid = |api_key: &str, public_key: &str, private_key: &str, key_id: &str| {
            validate_network_tokenization_credentials_format(
                &admin_types::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(
                    admin_types::InternalNetworkTokenizationCredentials {
                        token_service_api_key: Secret::new(api_key.to_string()),
                        public_key: Secret::new(public_key.to_string()),
                        private_key: Secret::new(private_key.to_string()),
                        key_id: Secret::new(key_id.to_string()),
                        token_service_merchant_id: None,
                    },
                ),
            )
            .is_ok()
        };

        assert!(is_valid("api_key", &public_key, &private_key, "key_id"));
        assert!(!is_valid(" ", &public_key, &private_key, "key_id"));
        assert!(!is_valid("api_key", &public_key, &private_key, ""));
        assert!(!is_valid("api_key", "not_a_key", &private_key, "key_id"));
        assert!(!is_valid("api_key", &public_key, "not_a_key", "key_id"));
        // Public and private keys swapped
        assert!(!is_valid("api_key", &private_key, &public_key, "key_id"));

        let is_valid_merchant_id = |merchant_id: &str| {
            validate_network_tokenization_credentials_format(
                &admin_types::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(
                    admin_types::InternalNetworkTokenizationCredentials {
                        token_service_api_key: Secret::new("api_key".to_string()),
                        public_key: Secret::new(public_key.clone()),
                        private_key: Secret::new(private_key.clone()),
                        key_id: Secret::new("key_id".to_string()),
                        token_service_merchant_id: Some(merchant_id.to_string()),
                    },
                ),
            )
            .is_ok()
        };

        assert!(is_valid_merchant_id("merchant_1"));
        assert!(!is_valid_merchant_id(" "));

        let is_valid_sub_merchant_id = |sub_merchant_id: &str| {
            validate_network_tokenization_credentials_format(
                &admin_types::NetworkTokeizationProviderCredentials::SubMerchantId(
                    sub_merchant_id.to_string(),
                ),
            )
            .is_ok()
        };

        assert!(is_valid_sub_merchant_id("sub_merchant_1"));
        assert!(!is_valid_sub_merchant_id(" "));

        let sub_merchant_id = admin_types::NetworkTokeizationProviderCredentials::SubMerchantId(
            "sub_merchant_1".to_string(),
        );
        let own_credentials =
            admin_types::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(
                admin_types::InternalNetworkTokenizationCredentials {
                    token_service_api_key: Secret::new("api_key".to_string()),
                    public_key: Secret::new(public_key),
                    private_key: Secret::new(private_key),
                    key_id: Secret::new("key_id".to_string()),
                    token_service_merchant_id: None,
                },
            );

        for (credentials, merchant_account_type, is_allowed) in [
            (&sub_merchant_id, MerchantAccountType::Connected, true),
            (&sub_merchant_id, MerchantAccountType::Standard, false),
            (&sub_merchant_id, MerchantAccountType::Platform, false),
            (&own_credentials, MerchantAccountType::Connected, false),
            (&own_credentials, MerchantAccountType::Standard, true),
            (&own_credentials, MerchantAccountType::Platform, true),
        ] {
            assert_eq!(
                validate_network_tokenization_credentials_for_merchant_account_type(
                    credentials,
                    merchant_account_type,
                )
                .is_ok(),
                is_allowed
            );
        }
    }
}
