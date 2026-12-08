use std::sync::LazyLock;

use common_enums::{Owner, UserAuthType};
use common_types::user::{AuthConfig, AuthMethod};
use diesel_models::user_authentication_method as storage;
use error_stack::report;

use crate::core::errors::{UserErrors, UserResult};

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

pub fn validate_unique_auth_methods(auth_config: &AuthConfig) -> UserResult<()> {
    let AuthConfig::V1(auth_config) = auth_config;
    let mut seen = Vec::new();
    for auth_type in auth_config.auth_methods.iter().map(AuthMethod::auth_type) {
        if seen.contains(&auth_type) {
            return Err(report!(UserErrors::InvalidAuthMethodOperationWithMessage(
                format!("Auth method {auth_type:?} is listed more than once")
            )));
        }
        seen.push(auth_type);
    }

    Ok(())
}
