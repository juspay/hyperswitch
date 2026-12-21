use std::str::FromStr;

use api_models::admin::{
    GeneratePaymentResponseHashKeyRequest, GeneratePaymentResponseHashKeyResponse,
    PaymentResponseHashKeyScope,
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{Maskable, Secret};

use crate::{
    core::errors::{self, RouterResponse, RouterResult, StorageErrorExt},
    routes::SessionState,
    services::{
        authentication::{
            AuthenticateAndFetch, AuthenticationData, JWTAuthMerchantFromRoute,
            JWTAuthProfileFromRoute,
        },
        authorization::permissions::Permission,
        ApplicationResponse,
    },
    types::domain,
};

#[derive(Clone, Debug)]
pub enum HashKeyTarget {
    Profile(common_utils::id_type::ProfileId),
    Merchant(common_utils::id_type::MerchantId),
}

impl TryFrom<&GeneratePaymentResponseHashKeyRequest> for HashKeyTarget {
    type Error = error_stack::Report<errors::ApiErrorResponse>;

    fn try_from(request: &GeneratePaymentResponseHashKeyRequest) -> Result<Self, Self::Error> {
        match request.scope {
            PaymentResponseHashKeyScope::Profile => {
                common_utils::id_type::ProfileId::from_str(&request.scope_id)
                    .map(Self::Profile)
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "scope_id".into(),
                    })
                    .attach_printable("scope_id is not a valid profile id")
            }
            PaymentResponseHashKeyScope::Merchant => {
                common_utils::id_type::MerchantId::wrap(request.scope_id.clone())
                    .map(Self::Merchant)
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "scope_id".into(),
                    })
                    .attach_printable("scope_id is not a valid merchant id")
            }
        }
    }
}

impl HashKeyTarget {
    pub fn scope(&self) -> PaymentResponseHashKeyScope {
        match self {
            Self::Profile(_) => PaymentResponseHashKeyScope::Profile,
            Self::Merchant(_) => PaymentResponseHashKeyScope::Merchant,
        }
    }

    pub fn scope_id(&self) -> String {
        match self {
            Self::Profile(profile_id) => profile_id.get_string_repr().to_owned(),
            Self::Merchant(merchant_id) => merchant_id.get_string_repr().to_owned(),
        }
    }

    pub fn jwt_authenticator(
        &self,
    ) -> Box<dyn AuthenticateAndFetch<AuthenticationData, SessionState> + Send + Sync> {
        match self {
            Self::Profile(profile_id) => Box::new(JWTAuthProfileFromRoute {
                profile_id: profile_id.clone(),
                required_permission: Permission::ProfileAccountWrite,
                allow_connected: false,
                allow_platform: false,
            }),
            Self::Merchant(merchant_id) => Box::new(JWTAuthMerchantFromRoute {
                merchant_id: merchant_id.clone(),
                required_permission: Permission::MerchantAccountWrite,
                allow_connected: false,
                allow_platform: false,
            }),
        }
    }

    fn already_set(&self) -> error_stack::Report<errors::ApiErrorResponse> {
        report!(errors::ApiErrorResponse::PaymentResponseHashKeyAlreadySet {
            scope: self.scope_label().to_string(),
        })
    }

    fn scope_label(&self) -> &'static str {
        match self {
            Self::Profile(_) => "profile",
            Self::Merchant(_) => "merchant account",
        }
    }
}

struct HashKeyGeneration<'a> {
    state: &'a SessionState,
    processor: &'a domain::Processor,
    target: HashKeyTarget,
}

impl HashKeyGeneration<'_> {
    fn new_key() -> Secret<String> {
        Secret::new(common_utils::crypto::generate_cryptographically_secure_random_string(64))
    }

    async fn run(&self) -> RouterResult<Secret<String>> {
        let key = Self::new_key();
        let persisted = match &self.target {
            HashKeyTarget::Profile(profile_id) => {
                self.persist_for_profile(profile_id, &key).await?
            }
            HashKeyTarget::Merchant(merchant_id) => {
                self.persist_for_merchant(merchant_id, &key).await?
            }
        };

        persisted
            .then_some(key)
            .ok_or_else(|| self.target.already_set())
    }

    async fn persist_for_profile(
        &self,
        profile_id: &common_utils::id_type::ProfileId,
        key: &Secret<String>,
    ) -> RouterResult<bool> {
        let db = self.state.accounts_store.as_ref();
        let key_store = self.processor.get_key_store();
        let merchant_id = self.processor.get_account().get_id();

        db.find_business_profile_by_merchant_id_profile_id(key_store, merchant_id, profile_id)
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })
            .attach_printable("Failed to fetch the profile to generate the hash key for")?;

        db.set_profile_payment_response_hash_key_if_unset(
            key_store,
            merchant_id,
            profile_id,
            key.clone(),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to store the payment response hash key for the profile")
        .map(|updated_profile| updated_profile.is_some())
    }

    async fn persist_for_merchant(
        &self,
        merchant_id: &common_utils::id_type::MerchantId,
        key: &Secret<String>,
    ) -> RouterResult<bool> {
        self.state
            .accounts_store
            .set_merchant_payment_response_hash_key_if_unset(
                merchant_id,
                key.clone(),
                self.processor.get_key_store(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to store the payment response hash key for the merchant")
            .map(|updated_account| updated_account.is_some())
    }
}

pub async fn generate_payment_response_hash_key(
    state: SessionState,
    platform: domain::Platform,
    request: GeneratePaymentResponseHashKeyRequest,
) -> RouterResponse<GeneratePaymentResponseHashKeyResponse> {
    let target = HashKeyTarget::try_from(&request)?;
    let key = HashKeyGeneration {
        state: &state,
        processor: platform.get_processor(),
        target: target.clone(),
    }
    .run()
    .await?;

    Ok(ApplicationResponse::JsonWithHeaders((
        GeneratePaymentResponseHashKeyResponse {
            scope: target.scope(),
            scope_id: target.scope_id(),
            payment_response_hash_key: key,
        },
        vec![(
            "Cache-Control".to_string(),
            Maskable::new_normal("no-store".to_string()),
        )],
    )))
}
