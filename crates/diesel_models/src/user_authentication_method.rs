use common_types::user::user_auth::OwnerName;
use common_utils::{encryption::Encryption, id_type};
#[cfg(feature = "postgres")]
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::enums;
#[cfg(feature = "postgres")]
use crate::schema::user_authentication_methods;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "postgres", derive(Identifiable, Queryable, Selectable))]
#[cfg_attr(feature = "deja", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = user_authentication_methods, check_for_backend(diesel::pg::Pg)))]
pub struct UserAuthenticationMethod {
    pub id: String,
    pub auth_id: String,
    pub owner_id: String,
    pub owner_type: enums::Owner,
    pub auth_type: enums::UserAuthType,
    pub private_config: Option<Encryption>,
    pub public_config: Option<serde_json::Value>,
    pub allow_signup: bool,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
    pub email_domain: String,
    pub org_id: Option<id_type::OrganizationId>,
    pub config: Option<Encryption>,
    pub owner_name: Option<OwnerName>,
}

#[derive(router_derive::Setter, Clone, Debug, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(Insertable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = user_authentication_methods))]
pub struct UserAuthenticationMethodNew {
    pub id: String,
    pub auth_id: String,
    pub owner_id: String,
    pub owner_type: enums::Owner,
    pub auth_type: enums::UserAuthType,
    pub private_config: Option<Encryption>,
    pub public_config: Option<serde_json::Value>,
    pub allow_signup: bool,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
    pub email_domain: String,
    pub org_id: Option<id_type::OrganizationId>,
    pub config: Option<Encryption>,
    pub owner_name: Option<OwnerName>,
}

#[derive(Clone, Debug, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(AsChangeset))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = user_authentication_methods))]
pub struct OrgAuthenticationMethodUpdateInternal {
    pub private_config: Option<Encryption>,
    pub public_config: Option<serde_json::Value>,
    pub last_modified_at: PrimitiveDateTime,
    pub email_domain: Option<String>,
    pub config: Option<Encryption>,
    pub owner_name: Option<OwnerName>,
    pub org_id: Option<id_type::OrganizationId>,
}

pub enum UserAuthenticationMethodUpdate {
    UpdateConfig {
        private_config: Option<Encryption>,
        public_config: Option<serde_json::Value>,
    },
    EmailDomain {
        email_domain: String,
    },
    AuthConfig {
        config: Encryption,
    },
    OwnerName {
        owner_name: OwnerName,
    },
    OrgId {
        org_id: id_type::OrganizationId,
    },
}

impl From<UserAuthenticationMethodUpdate> for OrgAuthenticationMethodUpdateInternal {
    fn from(value: UserAuthenticationMethodUpdate) -> Self {
        let unchanged = Self {
            private_config: None,
            public_config: None,
            last_modified_at: common_utils::date_time::now(),
            email_domain: None,
            config: None,
            owner_name: None,
            org_id: None,
        };

        match value {
            UserAuthenticationMethodUpdate::UpdateConfig {
                private_config,
                public_config,
            } => Self {
                private_config,
                public_config,
                ..unchanged
            },
            UserAuthenticationMethodUpdate::EmailDomain { email_domain } => Self {
                email_domain: Some(email_domain),
                ..unchanged
            },
            UserAuthenticationMethodUpdate::AuthConfig { config } => Self {
                config: Some(config),
                ..unchanged
            },
            UserAuthenticationMethodUpdate::OwnerName { owner_name } => Self {
                owner_name: Some(owner_name),
                ..unchanged
            },
            UserAuthenticationMethodUpdate::OrgId { org_id } => Self {
                org_id: Some(org_id),
                ..unchanged
            },
        }
    }
}
