#[cfg(feature = "v1")]
use api_models::admin as admin_api;
use api_models::user as user_api;
#[cfg(feature = "v1")]
use common_enums::connector_enums;
use common_enums::UserAuthType;
use common_types::user::user_auth::{
    AuthConfig, AuthMethod, AuthMethodV1, AuthType, MagicLinkConfig, SsoConfig, SsoConfigV1,
};
use common_utils::{
    encryption::Encryption,
    errors::CustomResult,
    id_type, type_name,
    types::{keymanager::Identifier, user::LineageContext},
};
use diesel_models::organization::{self, OrganizationBridge};
use error_stack::ResultExt;
use external_services::superposition::{Config, SuperpositionClient};
#[cfg(feature = "v1")]
use hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount as DomainMerchantConnectorAccount;
use hyperswitch_masking::{ExposeInterface, Secret};
use redis_interface::RedisConnectionWithContext;
use router_env::{env, instrument, logger, tracing::Instrument};

use crate::{
    consts::user::{REDIS_SSO_PREFIX, REDIS_SSO_TTL},
    core::{
        configs::{
            dimension_config::{PasswordFlowDisabled, RecoveryCodesDisabled},
            dimension_state,
        },
        errors::{StorageError, StorageErrorExt, UserErrors, UserResult},
    },
    routes::SessionState,
    services::{
        authentication::{blacklist, AuthToken, UserFromToken},
        authorization::roles::RoleInfo,
    },
    types::{
        domain::{self, MerchantAccount, UserFromStorage},
        transformers::{ForeignFrom, ForeignTryFrom},
    },
};

pub mod dashboard_metadata;
pub mod password;
#[cfg(feature = "dummy_connector")]
pub mod sample_data;
pub mod theme;
pub mod two_factor_auth;
pub mod user_auth;

impl UserFromToken {
    pub async fn get_merchant_account_from_db(
        &self,
        state: SessionState,
    ) -> UserResult<MerchantAccount> {
        let key_store_master_key = state.store.get_master_key().to_vec().into();
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(&self.merchant_id, &key_store_master_key)
            .await
            .map_err(|e| {
                if e.current_context().is_db_not_found() {
                    e.change_context(UserErrors::MerchantIdNotFound)
                } else {
                    e.change_context(UserErrors::InternalServerError)
                }
            })?;
        let merchant_account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(&self.merchant_id, &key_store)
            .await
            .map_err(|e| {
                if e.current_context().is_db_not_found() {
                    e.change_context(UserErrors::MerchantIdNotFound)
                } else {
                    e.change_context(UserErrors::InternalServerError)
                }
            })?;
        Ok(merchant_account)
    }

    pub async fn get_active_user_from_db(
        &self,
        state: &SessionState,
    ) -> UserResult<UserFromStorage> {
        let user = state
            .global_store
            .find_active_user_by_user_id(&self.user_id)
            .await
            .change_context(UserErrors::InternalServerError)?;
        Ok(user.into())
    }

    pub async fn get_role_info_from_db(&self, state: &SessionState) -> UserResult<RoleInfo> {
        RoleInfo::from_role_id_org_id_tenant_id(
            state,
            &self.role_id,
            &self.org_id,
            self.tenant_id.as_ref().unwrap_or(&state.tenant.tenant_id),
        )
        .await
        .change_context(UserErrors::InternalServerError)
    }
}

pub async fn generate_jwt_auth_token_with_attributes(
    state: &SessionState,
    user_id: String,
    merchant_id: id_type::MerchantId,
    org_id: id_type::OrganizationId,
    role_id: String,
    profile_id: id_type::ProfileId,
    tenant_id: Option<id_type::TenantId>,
) -> UserResult<Secret<String>> {
    let role_info = RoleInfo::from_role_id_org_id_tenant_id(
        state,
        &role_id,
        &org_id,
        tenant_id.as_ref().unwrap_or(&state.tenant.tenant_id),
    )
    .await
    .change_context(UserErrors::InternalServerError)?;
    let token = AuthToken::new_token(
        user_id,
        merchant_id,
        &role_info,
        &state.conf,
        org_id,
        profile_id,
        tenant_id,
    )
    .await?;
    Ok(Secret::new(token))
}

#[allow(unused_variables)]
pub fn get_verification_days_left(
    state: &SessionState,
    user: &UserFromStorage,
) -> UserResult<Option<i64>> {
    #[cfg(feature = "email")]
    return user.get_verification_days_left(state);
    #[cfg(not(feature = "email"))]
    return Ok(None);
}

pub async fn get_active_user_from_db_by_email(
    state: &SessionState,
    email: domain::UserEmail,
) -> CustomResult<UserFromStorage, StorageError> {
    state
        .global_store
        .find_active_user_by_user_email(&email)
        .await
        .map(UserFromStorage::from)
}

pub fn get_redis_connection_for_global_tenant(
    state: &SessionState,
) -> UserResult<RedisConnectionWithContext> {
    state
        .global_store
        .get_redis_conn()
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Failed to get redis connection")
}

/// Clears the user's recent 2FA verification state and blacklists every token
/// issued to them so far. Used by signout and when a Dashboard session expires
/// from inactivity.
pub async fn end_user_sessions(state: &SessionState, user_id: &str) -> UserResult<()> {
    two_factor_auth::delete_totp_from_redis(state, user_id).await?;
    two_factor_auth::delete_recovery_code_from_redis(state, user_id).await?;
    two_factor_auth::delete_totp_secret_from_redis(state, user_id).await?;

    blacklist::insert_user_in_blacklist(state, user_id).await
}

impl ForeignFrom<&user_api::AuthConfig> for UserAuthType {
    fn foreign_from(from: &user_api::AuthConfig) -> Self {
        match *from {
            user_api::AuthConfig::OpenIdConnect { .. } => Self::OpenIdConnect,
            user_api::AuthConfig::Password => Self::Password,
            user_api::AuthConfig::MagicLink => Self::MagicLink,
        }
    }
}

pub async fn construct_public_and_private_db_configs(
    state: &SessionState,
    auth_config: &user_api::AuthConfig,
    encryption_key: &[u8],
    id: String,
) -> UserResult<(Option<Encryption>, Option<serde_json::Value>)> {
    match auth_config {
        user_api::AuthConfig::OpenIdConnect {
            private_config,
            public_config,
        } => {
            let private_config_value = serde_json::to_value(private_config.clone())
                .change_context(UserErrors::InternalServerError)
                .attach_printable("Failed to convert auth config to json")?;

            let encrypted_config = domain::types::crypto_operation::<
                serde_json::Value,
                hyperswitch_masking::WithType,
            >(
                &state.into(),
                type_name!(diesel_models::user::User),
                domain::types::CryptoOperation::Encrypt(private_config_value.into()),
                Identifier::UserAuth(id),
                encryption_key,
            )
            .await
            .and_then(|val| val.try_into_operation())
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Failed to encrypt auth config")?;

            Ok((
                Some(encrypted_config.into()),
                Some(
                    serde_json::to_value(public_config.clone())
                        .change_context(UserErrors::InternalServerError)
                        .attach_printable("Failed to convert auth config to json")?,
                ),
            ))
        }
        user_api::AuthConfig::Password | user_api::AuthConfig::MagicLink => Ok((None, None)),
    }
}

pub fn parse_value<T>(value: serde_json::Value, type_name: &str) -> UserResult<T>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value::<T>(value)
        .change_context(UserErrors::InternalServerError)
        .attach_printable(format!("Unable to parse {type_name}"))
}

pub async fn decrypt_oidc_private_config(
    state: &SessionState,
    encrypted_config: Option<Encryption>,
    id: String,
) -> UserResult<user_api::OpenIdConnectPrivateConfig> {
    let user_auth_key = hex::decode(
        state
            .conf
            .user_auth_methods
            .get_inner()
            .encryption_key
            .clone()
            .expose(),
    )
    .change_context(UserErrors::InternalServerError)
    .attach_printable("Failed to decode DEK")?;

    let private_config =
        domain::types::crypto_operation::<serde_json::Value, hyperswitch_masking::WithType>(
            &state.into(),
            type_name!(diesel_models::user::User),
            domain::types::CryptoOperation::DecryptOptional(encrypted_config),
            Identifier::UserAuth(id),
            &user_auth_key,
        )
        .await
        .and_then(|val| val.try_into_optionaloperation())
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Failed to decrypt private config")?
        .ok_or(UserErrors::InternalServerError)
        .attach_printable("Private config not found")?
        .into_inner()
        .expose();

    serde_json::from_value::<user_api::OpenIdConnectPrivateConfig>(private_config)
        .change_context(UserErrors::InternalServerError)
        .attach_printable("unable to parse OpenIdConnectPrivateConfig")
}

pub async fn find_auth_config_by_owner_name(
    state: &SessionState,
    owner_name: &str,
) -> UserResult<(String, AuthConfig)> {
    let owner_name = domain::user_authentication_method::OwnerName::new(owner_name)
        .change_context(UserErrors::AuthConfigNotFound)?;

    let auth_method = state
        .store
        .get_user_authentication_method_by_owner_name(owner_name.get_inner())
        .await
        .to_not_found_response(UserErrors::AuthConfigNotFound)?;

    let auth_config = decrypt_auth_config(state, auth_method.config, auth_method.id.clone())
        .await?
        .ok_or(UserErrors::AuthConfigNotFound)?;

    Ok((auth_method.id, auth_config))
}

pub fn get_default_magic_link(state: &SessionState) -> AuthMethod {
    AuthMethod::V1(AuthMethodV1::MagicLink(MagicLinkConfig::V1(
        state.conf.user.default_magic_link_config.clone(),
    )))
}

pub fn get_magic_link_from_auth_config(auth_config: &AuthConfig) -> UserResult<AuthMethod> {
    auth_config
        .auth_methods()
        .iter()
        .find(|auth_method| match auth_method {
            AuthMethod::V1(AuthMethodV1::MagicLink(_)) => true,
            AuthMethod::V1(AuthMethodV1::Okta(_) | AuthMethodV1::Google(_)) => false,
        })
        .cloned()
        .ok_or(UserErrors::InvalidUserAuthMethodOperation)
        .attach_printable("Magic link is not enabled for the owner")
}

pub fn get_sso_from_auth_config(
    auth_config: &AuthConfig,
    sso_type: AuthType,
) -> UserResult<(&AuthMethod, &SsoConfigV1)> {
    auth_config
        .auth_methods()
        .iter()
        .find_map(|auth_method| {
            let AuthMethod::V1(auth_method_v1) = auth_method;
            match (auth_method_v1, sso_type) {
                (AuthMethodV1::Okta(SsoConfig::V1(sso_config)), AuthType::Okta)
                | (AuthMethodV1::Google(SsoConfig::V1(sso_config)), AuthType::Google) => {
                    Some((auth_method, sso_config))
                }
                (AuthMethodV1::MagicLink(_), _)
                | (AuthMethodV1::Okta(_), AuthType::MagicLink | AuthType::Google)
                | (AuthMethodV1::Google(_), AuthType::MagicLink | AuthType::Okta) => None,
            }
        })
        .ok_or(UserErrors::InvalidUserAuthMethodOperation)
        .attach_printable("Sso type is not enabled for the owner")
}

pub async fn is_auth_v2_enabled(state: &SessionState) -> bool {
    let dimensions: dimension_state::DimensionsGlobal = dimension_state::Dimensions::new();
    dimensions
        .get_user_auth_v2_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await
}

pub async fn set_sso_id_in_redis(
    state: &SessionState,
    oidc_state: Secret<String>,
    sso_id: String,
) -> UserResult<()> {
    let connection = get_redis_connection_for_global_tenant(state)?;
    let key = get_oidc_key(&oidc_state.expose());
    connection
        .set_key_with_expiry(&key.into(), sso_id, REDIS_SSO_TTL)
        .await
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Failed to set sso id in redis")
}

pub async fn get_sso_id_from_redis(
    state: &SessionState,
    oidc_state: Secret<String>,
) -> UserResult<String> {
    let connection = get_redis_connection_for_global_tenant(state)?;
    let key = get_oidc_key(&oidc_state.expose());
    connection
        .get_key::<Option<String>>(&key.into())
        .await
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Failed to get sso id from redis")?
        .ok_or(UserErrors::SSOFailed)
        .attach_printable("Cannot find oidc state in redis. Oidc state invalid or expired")
}

fn get_oidc_key(oidc_state: &str) -> String {
    format!("{REDIS_SSO_PREFIX}{oidc_state}")
}

pub fn get_oidc_sso_redirect_url(state: &SessionState, provider: &str) -> String {
    format!("{}/redirect/oidc/{}", state.conf.user.base_url, provider)
}

pub fn is_sso_auth_type(auth_type: UserAuthType) -> bool {
    match auth_type {
        UserAuthType::OpenIdConnect => true,
        UserAuthType::Password | UserAuthType::MagicLink => false,
    }
}

#[cfg(feature = "v1")]
pub fn create_merchant_account_request_for_org(
    req: user_api::UserOrgMerchantCreateRequest,
    org: organization::Organization,
    product_type: common_enums::MerchantProductType,
) -> UserResult<api_models::admin::MerchantAccountCreate> {
    let merchant_id = generate_env_specific_merchant_id(req.merchant_name.clone().expose())?;

    let company_name = domain::UserCompanyName::new(req.merchant_name.expose())?;
    Ok(api_models::admin::MerchantAccountCreate {
        merchant_id,
        metadata: None,
        locker_id: None,
        return_url: None,
        merchant_name: Some(Secret::new(company_name.get_secret())),
        webhook_details: None,
        publishable_key: None,
        organization_id: Some(org.get_organization_id()),
        merchant_details: None,
        routing_algorithm: None,
        parent_merchant_id: None,
        sub_merchants_enabled: None,
        frm_routing_algorithm: None,
        #[cfg(feature = "payouts")]
        payout_routing_algorithm: None,
        primary_business_details: None,
        payment_response_hash_key: None,
        enable_payment_response_hash: None,
        redirect_to_merchant_with_http_post: None,
        pm_collect_link_config: None,
        product_type: Some(product_type),
        merchant_account_type: None,
        network_tokenization_credentials: None,
    })
}

pub async fn is_password_flow_disabled(superposition_client: &SuperpositionClient) -> bool {
    PasswordFlowDisabled::fetch(superposition_client, None, None)
        .await
        .unwrap_or_else(|_| PasswordFlowDisabled::default_value())
}

pub async fn is_recovery_codes_disabled(superposition_client: &SuperpositionClient) -> bool {
    RecoveryCodesDisabled::fetch(superposition_client, None, None)
        .await
        .unwrap_or_else(|_| RecoveryCodesDisabled::default_value())
}

pub async fn validate_email_domain_auth_type_using_db(
    state: &SessionState,
    email: &domain::UserEmail,
    required_auth_type: UserAuthType,
) -> UserResult<()> {
    let domain = email.extract_domain()?;
    let user_auth_methods = state
        .store
        .list_user_authentication_methods_for_email_domain(domain)
        .await
        .change_context(UserErrors::InternalServerError)?;

    (user_auth_methods.is_empty()
        || user_auth_methods
            .iter()
            .any(|auth_method| auth_method.auth_type == required_auth_type))
    .then_some(())
    .ok_or(UserErrors::InvalidUserAuthMethodOperation.into())
}

pub fn spawn_async_lineage_context_update_to_db(
    state: &SessionState,
    user_id: &str,
    lineage_context: LineageContext,
) {
    let state = state.clone();
    let lineage_context = lineage_context.clone();
    let user_id = user_id.to_owned();
    let lineage_update = async move {
        match state
            .global_store
            .update_active_user_by_user_id(
                &user_id,
                diesel_models::user::UserUpdate::LineageContextUpdate { lineage_context },
            )
            .await
        {
            Ok(_) => {
                logger::debug!("Successfully updated lineage context for user {}", user_id);
            }
            Err(e) => {
                logger::error!(
                    "Failed to update lineage context for user {}: {:?}",
                    user_id,
                    e
                );
            }
        }
    };
    tokio::spawn(lineage_update.in_current_span());
}

pub fn generate_env_specific_merchant_id(value: String) -> UserResult<id_type::MerchantId> {
    if matches!(env::which(), env::Env::Production) {
        let raw_id = domain::MerchantId::new(value)?;
        Ok(id_type::MerchantId::try_from(raw_id)?)
    } else {
        Ok(id_type::MerchantId::new_from_unix_timestamp())
    }
}

pub fn get_base_url(state: &SessionState) -> &str {
    if !state.conf.multitenancy.enabled {
        &state.conf.user.base_url
    } else {
        &state.tenant.user.control_center_url
    }
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn build_cloned_connector_create_request(
    source_mca: DomainMerchantConnectorAccount,
    destination_profile_id: id_type::ProfileId,
    destination_connector_label: Option<String>,
    payment_method_types: &std::collections::HashMap<
        common_enums::PaymentMethod,
        std::collections::HashSet<common_enums::PaymentMethodType>,
    >,
) -> UserResult<admin_api::MerchantConnectorCreate> {
    let source_mca_name = source_mca
        .connector_name
        .parse::<connector_enums::Connector>()
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Invalid connector name received")?;

    let connector_account_details = source_mca.connector_account_details.clone().into_inner();

    let source_mca = admin_api::MerchantConnectorResponse::foreign_try_from(source_mca)
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Unable to convert merchant connector account to response")?;

    let payment_methods_enabled = source_mca.payment_methods_enabled.map(|payment_methods| {
        payment_methods
            .into_iter()
            .filter_map(|mut payment_method| {
                let allowed_subtypes = payment_method_types.get(&payment_method.payment_method)?;
                if let Some(subtypes) = payment_method.payment_method_types.as_mut() {
                    subtypes
                        .retain(|subtype| allowed_subtypes.contains(&subtype.payment_method_type));
                    if subtypes.is_empty() {
                        return None;
                    }
                }
                Some(payment_method)
            })
            .collect::<Vec<_>>()
    });

    Ok(admin_api::MerchantConnectorCreate {
        connector_type: source_mca.connector_type,
        connector_name: source_mca_name,
        connector_label: destination_connector_label.or(source_mca.connector_label),
        merchant_connector_id: None,
        connector_account_details: Some(connector_account_details),
        test_mode: source_mca.test_mode,
        disabled: source_mca.disabled,
        payment_methods_enabled,
        metadata: source_mca.metadata,
        business_country: source_mca.business_country,
        business_label: source_mca.business_label,
        business_sub_label: source_mca.business_sub_label,
        frm_configs: source_mca.frm_configs,
        connector_webhook_details: source_mca.connector_webhook_details,
        profile_id: Some(destination_profile_id),
        pm_auth_config: None,
        connector_wallets_details: source_mca.connector_wallets_details,
        status: Some(source_mca.status),
        additional_merchant_data: source_mca.additional_merchant_data,
    })
}
