use std::sync::LazyLock;

use common_enums::{Owner, UserAuthType};
use diesel_models::user_authentication_method as storage;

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
