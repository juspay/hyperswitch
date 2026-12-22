#[cfg(feature = "v1")]
use std::str::FromStr;

#[cfg(feature = "v1")]
use api_models::admin::{
    GeneratePaymentResponseHashKeyRequest, GeneratePaymentResponseHashKeyResponse,
    MerchantAccountCreate, MerchantAccountResponse, MerchantAccountUpdate,
    PaymentResponseHashKeyScope, PaymentResponseHashKeyView, ProfileCreate, ProfileResponse,
    ProfileUpdate,
};
#[cfg(feature = "v1")]
use error_stack::{report, ResultExt};
#[cfg(feature = "v1")]
use hyperswitch_masking::{Maskable, Secret};

#[cfg(feature = "v1")]
use crate::{
    core::errors::{self, RouterResponse, RouterResult, StorageErrorExt},
    reject_request_field,
    routes::SessionState,
    services::{
        api_version::{ChangeContext, Era, Loaded},
        authentication::{
            AuthenticateAndFetch, AuthenticationData, JWTAuthMerchantFromRoute,
            JWTAuthProfileFromRoute,
        },
        authorization::permissions::Permission,
        ApplicationResponse,
    },
    types::{domain, storage},
};

#[cfg(feature = "v1")]
fn reject_restricted_fields(
    requested_key: &Option<Secret<String>>,
    requested_flag: Option<bool>,
) -> RouterResult<()> {
    reject_request_field!(requested_key.is_some(), "payment_response_hash_key");
    reject_request_field!(requested_flag.is_some(), "enable_payment_response_hash");
    Ok(())
}

#[cfg(feature = "v1")]
pub fn reject_merchant_create_fields(
    request: &MerchantAccountCreate,
    _context: &ChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn reject_merchant_update_fields(
    request: &MerchantAccountUpdate,
    _context: &ChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn reject_profile_create_fields(
    request: &ProfileCreate,
    _context: &ChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn reject_profile_update_fields(
    request: &ProfileUpdate,
    _context: &ChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
fn present_fields(
    key: &mut Option<PaymentResponseHashKeyView>,
    enable_flag: &mut Option<bool>,
    context: &ChangeContext,
) {
    match context.is_active() {
        true => *enable_flag = None,
        false => *key = key.take().map(PaymentResponseHashKeyView::reveal),
    }
}

#[cfg(feature = "v1")]
pub fn present_merchant(
    response: &mut MerchantAccountResponse,
    context: &ChangeContext,
) -> RouterResult<()> {
    present_fields(
        &mut response.payment_response_hash_key,
        &mut response.enable_payment_response_hash,
        context,
    );
    Ok(())
}

#[cfg(feature = "v1")]
pub fn present_merchants(
    responses: &mut [MerchantAccountResponse],
    context: &ChangeContext,
) -> RouterResult<()> {
    responses
        .iter_mut()
        .try_for_each(|response| present_merchant(response, context))
}

#[cfg(feature = "v1")]
pub fn present_profile(
    response: &mut ProfileResponse,
    context: &ChangeContext,
) -> RouterResult<()> {
    present_fields(
        &mut response.payment_response_hash_key,
        &mut response.enable_payment_response_hash,
        context,
    );
    Ok(())
}

#[cfg(feature = "v1")]
pub fn present_profiles(
    responses: &mut [ProfileResponse],
    context: &ChangeContext,
) -> RouterResult<()> {
    responses
        .iter_mut()
        .try_for_each(|response| present_profile(response, context))
}

pub use hyperswitch_domain_models::payment_response_hash_key::EffectiveHashKey;

#[cfg(feature = "v1")]
pub trait HashKeyFields {
    fn key(&self) -> Option<&Secret<String>>;
    fn key_mut(&mut self) -> &mut Option<Secret<String>>;
    fn enable_flag(&self) -> Option<bool>;
    fn enable_flag_mut(&mut self) -> &mut Option<bool>;
    fn touches_webhook_details(&self) -> bool;
    fn has_webhook_url(&self) -> bool;
}

#[cfg(feature = "v1")]
macro_rules! impl_hash_key_fields {
    ($($request:ty),+ $(,)?) => {
        $(
            impl HashKeyFields for $request {
                fn key(&self) -> Option<&Secret<String>> {
                    self.payment_response_hash_key.as_ref()
                }

                fn key_mut(&mut self) -> &mut Option<Secret<String>> {
                    &mut self.payment_response_hash_key
                }

                fn enable_flag(&self) -> Option<bool> {
                    self.enable_payment_response_hash
                }

                fn enable_flag_mut(&mut self) -> &mut Option<bool> {
                    &mut self.enable_payment_response_hash
                }

                fn touches_webhook_details(&self) -> bool {
                    self.webhook_details.is_some()
                }

                fn has_webhook_url(&self) -> bool {
                    self.webhook_details
                        .as_ref()
                        .is_some_and(|details| details.webhook_url.is_some())
                }
            }
        )+
    };
}

#[cfg(feature = "v1")]
impl_hash_key_fields!(
    MerchantAccountCreate,
    MerchantAccountUpdate,
    ProfileCreate,
    ProfileUpdate
);

#[cfg(feature = "v1")]
impl Loaded {
    fn merchant_key(&self) -> Option<&Secret<String>> {
        self.merchant
            .as_ref()
            .and_then(|merchant| merchant.payment_response_hash_key.as_ref())
    }

    fn profile_key(&self) -> Option<&Secret<String>> {
        self.profile
            .as_ref()
            .and_then(|profile| profile.payment_response_hash_key.as_ref())
    }

    fn merchant_enable_flag(&self) -> Option<bool> {
        self.merchant
            .as_ref()
            .map(|merchant| merchant.enable_payment_response_hash)
    }

    fn profile_has_webhook_url(&self) -> bool {
        self.profile.as_ref().is_some_and(|profile| {
            profile
                .webhook_details
                .as_ref()
                .is_some_and(|details| details.webhook_url.is_some())
        })
    }

    pub fn has_key(&self) -> bool {
        self.profile_key().is_some() || self.merchant_key().is_some()
    }
}

#[cfg(feature = "v1")]
pub fn resolve_hash_key_on_create<R: HashKeyFields>(
    request: &mut R,
    loaded: &Loaded,
    context: &ChangeContext,
) -> RouterResult<()> {
    match context.era {
        Era::Legacy => {
            let key = match (request.key_mut().take(), loaded.merchant_key().cloned()) {
                (Some(supplied), _) => supplied,
                (None, Some(inherited)) => inherited,
                (None, None) => Secret::new(
                    common_utils::crypto::generate_cryptographically_secure_random_string(64),
                ),
            };
            let enable_flag = request
                .enable_flag()
                .or(loaded.merchant_enable_flag())
                .unwrap_or(true);
            *request.key_mut() = Some(key);
            *request.enable_flag_mut() = Some(enable_flag);
        }
        Era::Current => {
            *request.key_mut() = None;
            *request.enable_flag_mut() = Some(true);
        }
    }
    Ok(())
}

#[cfg(feature = "v1")]
pub fn require_key_for_webhook_url<R: HashKeyFields>(
    request: &mut R,
    loaded: &Loaded,
    _context: &ChangeContext,
) -> RouterResult<()> {
    let configures_webhook_url = request.touches_webhook_details()
        && (request.has_webhook_url() || loaded.profile_has_webhook_url());
    let key_exists = request.key().is_some() || loaded.has_key();

    match (configures_webhook_url, key_exists) {
        (true, false) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "Generate a payment response hash key using POST /payment_response_hash_key before configuring a webhook url".to_string(),
        })
        .attach_printable("Webhook url configured without a payment response hash key")),
        _ => Ok(()),
    }
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug)]
pub enum HashKeyTarget {
    Profile(common_utils::id_type::ProfileId),
    Merchant(common_utils::id_type::MerchantId),
}

#[cfg(feature = "v1")]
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

#[cfg(feature = "v1")]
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

#[cfg(feature = "v1")]
struct HashKeyGeneration<'a> {
    state: &'a SessionState,
    processor: &'a domain::Processor,
    target: HashKeyTarget,
}

#[cfg(feature = "v1")]
impl HashKeyGeneration<'_> {
    fn new_key() -> Secret<String> {
        Secret::new(common_utils::crypto::generate_cryptographically_secure_random_string(64))
    }

    async fn run(&self) -> RouterResult<Secret<String>> {
        let key = Self::new_key();
        match &self.target {
            HashKeyTarget::Profile(profile_id) => self.set_for_profile(profile_id, &key).await?,
            HashKeyTarget::Merchant(merchant_id) => {
                self.set_for_merchant(merchant_id, &key).await?
            }
        }
        Ok(key)
    }

    async fn set_for_profile(
        &self,
        profile_id: &common_utils::id_type::ProfileId,
        key: &Secret<String>,
    ) -> RouterResult<()> {
        let db = self.state.accounts_store.as_ref();
        let key_store = self.processor.get_key_store();

        let profile = db
            .find_business_profile_by_merchant_id_profile_id(
                key_store,
                self.processor.get_account().get_id(),
                profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })
            .attach_printable("Failed to fetch the profile to generate the hash key for")?;

        if profile.payment_response_hash_key.is_some() {
            return Err(self.target.already_set());
        }

        db.update_profile_by_profile_id(
            key_store,
            profile,
            domain::ProfileUpdate::PaymentResponseHashKeyUpdate {
                payment_response_hash_key: key.clone(),
            },
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to store the payment response hash key for the profile")
        .map(|_| ())
    }

    async fn set_for_merchant(
        &self,
        merchant_id: &common_utils::id_type::MerchantId,
        key: &Secret<String>,
    ) -> RouterResult<()> {
        if self
            .processor
            .get_account()
            .payment_response_hash_key
            .is_some()
        {
            return Err(self.target.already_set());
        }

        self.state
            .accounts_store
            .update_specific_fields_in_merchant(
                merchant_id,
                storage::MerchantAccountUpdate::PaymentResponseHashKeyUpdate {
                    payment_response_hash_key: key.clone(),
                },
                self.processor.get_key_store(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to store the payment response hash key for the merchant")
            .map(|_| ())
    }
}

#[cfg(feature = "v1")]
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
