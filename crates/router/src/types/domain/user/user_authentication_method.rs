use std::sync::LazyLock;

use common_enums::{Owner, UserAuthType};
use common_types::user::user_auth::{
    AuthMethod, AuthMethodV1, AuthType, EmailRestriction, MagicLinkConfig, Restriction,
    RoleRestriction, SsoConfig,
};
use diesel_models::{user_authentication_method as storage, user_role::UserRole};
use error_stack::ResultExt;
use hyperswitch_masking::PeekInterface;

use crate::{
    core::errors::{UserErrors, UserResult},
    db::user_role::ListUserRolesByUserIdPayload,
    routes::SessionState,
    types::domain::UserFromStorage,
};

pub static DEFAULT_USER_AUTH_METHOD: LazyLock<storage::UserAuthenticationMethod> =
    LazyLock::new(|| storage::UserAuthenticationMethod {
        id: String::from("hyperswitch_default"),
        auth_id: String::from("hyperswitch"),
        owner_id: String::from("hyperswitch"),
        owner_type: Owner::Tenant,
        auth_type: UserAuthType::Password,
        private_config: None,
        public_config: None,
        allow_signup: true,
        created_at: common_utils::date_time::now(),
        last_modified_at: common_utils::date_time::now(),
        email_domain: String::from("hyperswitch"),
        org_id: None,
        config: None,
        owner_name: None,
    });

#[async_trait::async_trait]
pub trait AuthMethodExt {
    async fn is_restricted_for(
        &self,
        user: &UserFromStorage,
        state: &SessionState,
    ) -> UserResult<bool>;
}

#[async_trait::async_trait]
impl AuthMethodExt for AuthMethod {
    async fn is_restricted_for(
        &self,
        user: &UserFromStorage,
        state: &SessionState,
    ) -> UserResult<bool> {
        let restrictions = match self {
            AuthMethod::V1(AuthMethodV1::MagicLink(MagicLinkConfig::V1(config))) => {
                &config.restrictions
            }
            AuthMethod::V1(
                AuthMethodV1::Okta(SsoConfig::V1(config))
                | AuthMethodV1::Google(SsoConfig::V1(config)),
            ) => &config.restrictions,
        };

        let user_roles = state
            .global_store
            .list_user_roles_by_user_id(ListUserRolesByUserIdPayload {
                user_id: user.get_user_id(),
                tenant_id: &state.tenant.tenant_id,
                org_id: None,
                merchant_id: None,
                profile_id: None,
                entity_id: None,
                version: None,
                status: None,
                limit: None,
            })
            .await
            .change_context(UserErrors::InternalServerError)?;

        Ok(restrictions
            .iter()
            .any(|restriction| restriction.is_restricted(user, &user_roles)))
    }
}

pub trait AuthTypeExt {
    fn is_sso(self) -> bool;
    fn name(self) -> &'static str;
}

impl AuthTypeExt for AuthType {
    fn is_sso(self) -> bool {
        match self {
            Self::MagicLink => false,
            Self::Okta | Self::Google => true,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::MagicLink => "magic_link",
            Self::Okta => "okta",
            Self::Google => "google",
        }
    }
}

pub trait RestrictionExt {
    fn is_restricted(&self, user: &UserFromStorage, user_roles: &[UserRole]) -> bool;
}

impl RestrictionExt for Restriction {
    fn is_restricted(&self, user: &UserFromStorage, user_roles: &[UserRole]) -> bool {
        match self {
            Self::Email(restriction) => restriction.is_restricted(user, user_roles),
            Self::Role(restriction) => restriction.is_restricted(user, user_roles),
        }
    }
}

impl RestrictionExt for EmailRestriction {
    fn is_restricted(&self, user: &UserFromStorage, _user_roles: &[UserRole]) -> bool {
        match self {
            Self::Contains(value) => !email_contains(user, value),
            Self::NotContains(value) => email_contains(user, value),
        }
    }
}

impl RestrictionExt for RoleRestriction {
    fn is_restricted(&self, _user: &UserFromStorage, user_roles: &[UserRole]) -> bool {
        match self {
            Self::NotHasRole(role_id) => user_roles
                .iter()
                .any(|user_role| &user_role.role_id == role_id),
        }
    }
}

fn email_contains(user: &UserFromStorage, value: &str) -> bool {
    user.get_email()
        .peek()
        .to_lowercase()
        .contains(&value.to_lowercase())
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SsoStateV2 {
    pub id: String,
    pub sso_type: AuthType,
}
