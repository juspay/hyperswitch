use common_enums::{Owner, UserAuthType};
use common_types::user::user_auth::{AuthConfig, OwnerName};
use common_utils::{
    encryption::Encryption,
    errors::{CustomResult, ValidationError},
    id_type, type_name,
    types::keymanager::{Identifier, KeyManagerState},
};
use diesel_models::user_authentication_method as storage;
use error_stack::ResultExt;
use hyperswitch_masking::{PeekInterface, Secret, WithType};
use time::PrimitiveDateTime;

use crate::{
    behaviour,
    type_encryption::{
        crypto_operation, CryptoOperation, EncryptedJsonType, OptionalEncryptableJsonType,
    },
};

#[derive(Clone, Debug)]
pub struct UserAuthenticationMethod {
    pub id: String,
    pub auth_id: String,
    pub owner_id: String,
    pub owner_type: Owner,
    pub auth_type: UserAuthType,
    pub private_config: Option<Encryption>,
    pub public_config: Option<serde_json::Value>,
    pub allow_signup: bool,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
    pub email_domain: String,
    pub org_id: Option<id_type::OrganizationId>,
    pub config: OptionalEncryptableJsonType<AuthConfig>,
    pub owner_name: Option<OwnerName>,
}

#[async_trait::async_trait]
impl behaviour::Conversion for UserAuthenticationMethod {
    type DstType = storage::UserAuthenticationMethod;
    type NewDstType = storage::UserAuthenticationMethodNew;

    async fn convert(self) -> CustomResult<Self::DstType, ValidationError> {
        Ok(storage::UserAuthenticationMethod {
            id: self.id,
            auth_id: self.auth_id,
            owner_id: self.owner_id,
            owner_type: self.owner_type,
            auth_type: self.auth_type,
            private_config: self.private_config,
            public_config: self.public_config,
            allow_signup: self.allow_signup,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
            email_domain: self.email_domain,
            org_id: self.org_id,
            config: self.config.map(Into::into),
            owner_name: self.owner_name,
        })
    }

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<UserAuthenticationMethod as behaviour::Conversion>::convert_back"))]
    async fn convert_back(
        state: &KeyManagerState,
        item: Self::DstType,
        key: &Secret<Vec<u8>>,
        key_manager_identifier: Identifier,
    ) -> CustomResult<Self, ValidationError> {
        let config = crypto_operation::<EncryptedJsonType<AuthConfig>, WithType>(
            state,
            type_name!(Self::DstType),
            CryptoOperation::DecryptOptional(item.config),
            key_manager_identifier,
            key.peek(),
        )
        .await
        .and_then(|value| value.try_into_optionaloperation())
        .change_context(ValidationError::InvalidValue {
            message: "Failed while decrypting auth config".to_string(),
        })?;

        Ok(Self {
            id: item.id,
            auth_id: item.auth_id,
            owner_id: item.owner_id,
            owner_type: item.owner_type,
            auth_type: item.auth_type,
            private_config: item.private_config,
            public_config: item.public_config,
            allow_signup: item.allow_signup,
            created_at: item.created_at,
            last_modified_at: item.last_modified_at,
            email_domain: item.email_domain,
            org_id: item.org_id,
            config,
            owner_name: item.owner_name,
        })
    }

    async fn construct_new(self) -> CustomResult<Self::NewDstType, ValidationError> {
        Ok(storage::UserAuthenticationMethodNew {
            id: self.id,
            auth_id: self.auth_id,
            owner_id: self.owner_id,
            owner_type: self.owner_type,
            auth_type: self.auth_type,
            private_config: self.private_config,
            public_config: self.public_config,
            allow_signup: self.allow_signup,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
            email_domain: self.email_domain,
            org_id: self.org_id,
            config: self.config.map(Into::into),
            owner_name: self.owner_name,
        })
    }
}
