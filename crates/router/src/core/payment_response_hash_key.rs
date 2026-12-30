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
use hyperswitch_domain_models::{
    hierarchical_config::{
        EnablePaymentResponseHash, HierarchicalConfig, MerPro, PaymentResponseHashKey,
    },
    versioning::{Caller, HookEnv, HookError, Layers, WriteKind},
};
#[cfg(feature = "v1")]
use hyperswitch_masking::{Maskable, Secret};

#[cfg(feature = "v1")]
use crate::{
    core::errors::{self, RouterResponse, RouterResult, StorageErrorExt},
    reject_request_field,
    routes::SessionState,
    services::{
        api_version::{ApiChangeContext, CallerKind},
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
    reject_request_field!(requested_key.is_some(), "payment_response_hash_key")?;
    reject_request_field!(requested_flag.is_some(), "enable_payment_response_hash")
}

#[cfg(feature = "v1")]
pub fn reject_merchant_create_fields(
    request: &MerchantAccountCreate,
    _context: &ApiChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn reject_merchant_update_fields(
    request: &MerchantAccountUpdate,
    _context: &ApiChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn reject_profile_create_fields(
    request: &ProfileCreate,
    _context: &ApiChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn reject_profile_update_fields(
    request: &ProfileUpdate,
    _context: &ApiChangeContext,
) -> RouterResult<()> {
    reject_restricted_fields(
        &request.payment_response_hash_key,
        request.enable_payment_response_hash,
    )
}

#[cfg(feature = "v1")]
pub fn legacy_reject_merchant_create_fields(
    request: &MerchantAccountCreate,
    context: &ApiChangeContext,
) -> RouterResult<()> {
    match context.caller {
        CallerKind::Client => reject_merchant_create_fields(request, context),
        CallerKind::Server => Ok(()),
    }
}

#[cfg(feature = "v1")]
pub fn legacy_reject_merchant_update_fields(
    request: &MerchantAccountUpdate,
    context: &ApiChangeContext,
) -> RouterResult<()> {
    match context.caller {
        CallerKind::Client => reject_merchant_update_fields(request, context),
        CallerKind::Server => Ok(()),
    }
}

#[cfg(feature = "v1")]
pub fn legacy_reject_profile_create_fields(
    request: &ProfileCreate,
    context: &ApiChangeContext,
) -> RouterResult<()> {
    match context.caller {
        CallerKind::Client => reject_profile_create_fields(request, context),
        CallerKind::Server => Ok(()),
    }
}

#[cfg(feature = "v1")]
pub fn legacy_reject_profile_update_fields(
    request: &ProfileUpdate,
    context: &ApiChangeContext,
) -> RouterResult<()> {
    match context.caller {
        CallerKind::Client => reject_profile_update_fields(request, context),
        CallerKind::Server => Ok(()),
    }
}

#[cfg(feature = "v1")]
fn present_current(enable_flag: &mut Option<bool>) {
    *enable_flag = None;
}

#[cfg(feature = "v1")]
fn present_legacy(key: &mut Option<PaymentResponseHashKeyView>) {
    *key = key.take().map(PaymentResponseHashKeyView::reveal);
}

#[cfg(feature = "v1")]
pub fn present_merchant(
    response: &mut MerchantAccountResponse,
    _context: &ApiChangeContext,
) -> RouterResult<()> {
    present_current(&mut response.enable_payment_response_hash);
    Ok(())
}

#[cfg(feature = "v1")]
pub fn present_merchants(
    responses: &mut [MerchantAccountResponse],
    context: &ApiChangeContext,
) -> RouterResult<()> {
    responses
        .iter_mut()
        .try_for_each(|response| present_merchant(response, context))
}

#[cfg(feature = "v1")]
pub fn present_profile(
    response: &mut ProfileResponse,
    _context: &ApiChangeContext,
) -> RouterResult<()> {
    present_current(&mut response.enable_payment_response_hash);
    Ok(())
}

#[cfg(feature = "v1")]
pub fn present_profiles(
    responses: &mut [ProfileResponse],
    context: &ApiChangeContext,
) -> RouterResult<()> {
    responses
        .iter_mut()
        .try_for_each(|response| present_profile(response, context))
}

#[cfg(feature = "v1")]
pub fn legacy_present_merchant(
    response: &mut MerchantAccountResponse,
    context: &ApiChangeContext,
) -> RouterResult<()> {
    match context.caller {
        CallerKind::Client => present_merchant(response, context),
        CallerKind::Server => {
            present_legacy(&mut response.payment_response_hash_key);
            Ok(())
        }
    }
}

#[cfg(feature = "v1")]
pub fn legacy_present_merchants(
    responses: &mut [MerchantAccountResponse],
    context: &ApiChangeContext,
) -> RouterResult<()> {
    responses
        .iter_mut()
        .try_for_each(|response| legacy_present_merchant(response, context))
}

#[cfg(feature = "v1")]
pub fn legacy_present_profile(
    response: &mut ProfileResponse,
    context: &ApiChangeContext,
) -> RouterResult<()> {
    match context.caller {
        CallerKind::Client => present_profile(response, context),
        CallerKind::Server => {
            present_legacy(&mut response.payment_response_hash_key);
            Ok(())
        }
    }
}

#[cfg(feature = "v1")]
pub fn legacy_present_profiles(
    responses: &mut [ProfileResponse],
    context: &ApiChangeContext,
) -> RouterResult<()> {
    responses
        .iter_mut()
        .try_for_each(|response| legacy_present_profile(response, context))
}

pub use hyperswitch_domain_models::payment_response_hash_key::EffectiveHashKey;

#[cfg(feature = "v1")]
pub fn effective_hash_key(
    profile: &domain::Profile,
    merchant: &domain::MerchantAccount,
) -> EffectiveHashKey {
    EffectiveHashKey::from(PaymentResponseHashKey::resolve(&MerPro::Profile {
        merchant,
        profile,
    }))
}

#[cfg(feature = "v1")]
const WEBHOOK_REQUIRES_KEY_MESSAGE: &str = "Generate a payment response hash key using POST /payment_response_hash_key before configuring a webhook url";

#[cfg(feature = "v1")]
pub trait HashKeyFields {
    fn key(&self) -> Option<&Secret<String>>;
    fn set_key(&mut self, key: Option<Secret<String>>);
    fn pending_flag(&self) -> Option<bool>;
    fn set_flag(&mut self, flag: bool);
    fn touches_webhook_details(&self) -> bool;
    fn has_webhook_url(&self) -> bool;
    fn parentage() -> Parentage;
}

#[cfg(feature = "v1")]
macro_rules! impl_hash_key_fields {
    ($($payload:ty => $parentage:expr),+ $(,)?) => {
        $(
            impl HashKeyFields for $payload {
                fn parentage() -> Parentage {
                    $parentage
                }

                fn key(&self) -> Option<&Secret<String>> {
                    self.payment_response_hash_key.as_ref()
                }

                fn set_key(&mut self, key: Option<Secret<String>>) {
                    self.payment_response_hash_key = key;
                }

                fn pending_flag(&self) -> Option<bool> {
                    self.enable_payment_response_hash
                }

                fn set_flag(&mut self, flag: bool) {
                    self.enable_payment_response_hash = Some(flag);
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
    diesel_models::business_profile::ProfileNew => Parentage::InheritsFromMerchant,
    diesel_models::business_profile::ProfileUpdateInternal => Parentage::InheritsFromMerchant,
    diesel_models::merchant_account::MerchantAccountNew => Parentage::HasNoParent,
    diesel_models::merchant_account::MerchantAccountUpdateInternal => Parentage::HasNoParent,
);

#[cfg(feature = "v1")]
fn generate_hash_key() -> Secret<String> {
    Secret::new(common_utils::crypto::generate_cryptographically_secure_random_string(64))
}

#[cfg(feature = "v1")]
#[derive(Clone, Copy)]
pub enum Parentage {
    InheritsFromMerchant,
    HasNoParent,
}

#[cfg(feature = "v1")]
enum MerchantLayer<'a> {
    Present(&'a domain::MerchantAccount),
    Absent,
}

#[cfg(feature = "v1")]
impl<'a> MerchantLayer<'a> {
    fn of(layers: &Layers<'a>) -> Self {
        match layers.merchant {
            Some(merchant) => Self::Present(merchant),
            None => Self::Absent,
        }
    }
}

#[cfg(feature = "v1")]
enum MerchantExpectation {
    Expected,
    NotExpected,
}

#[cfg(feature = "v1")]
impl MerchantExpectation {
    fn of<R: HashKeyFields>(kind: WriteKind) -> Self {
        match R::parentage() {
            Parentage::InheritsFromMerchant => Self::Expected,
            Parentage::HasNoParent => match kind {
                WriteKind::Create => Self::NotExpected,
                WriteKind::Update => Self::Expected,
            },
        }
    }
}

#[cfg(feature = "v1")]
fn inherited_dimension<'a, R: HashKeyFields>(
    layers: &Layers<'a>,
) -> Result<Option<MerPro<'a>>, HookError> {
    match MerchantLayer::of(layers) {
        MerchantLayer::Present(merchant) => Ok(Some(MerPro::Merchant { merchant })),
        MerchantLayer::Absent => match R::parentage() {
            Parentage::InheritsFromMerchant => Err(HookError::missing_layer("merchant")),
            Parentage::HasNoParent => Ok(None),
        },
    }
}

#[cfg(feature = "v1")]
fn effective_dimension<'a>(layers: &Layers<'a>) -> Option<MerPro<'a>> {
    match MerchantLayer::of(layers) {
        MerchantLayer::Present(merchant) => Some(match layers.profile {
            Some(profile) => MerPro::Profile { merchant, profile },
            None => MerPro::Merchant { merchant },
        }),
        MerchantLayer::Absent => None,
    }
}

#[cfg(feature = "v1")]
pub fn legacy_resolve_hash_key_and_flag<R: HashKeyFields>(
    payload: &mut R,
    env: &HookEnv<'_>,
) -> Result<(), HookError> {
    match (env.change.kind, env.change.caller) {
        (WriteKind::Create, Caller::Server) => {
            let inherited = inherited_dimension::<R>(&env.layers)?;
            let inherited_key = inherited.as_ref().and_then(PaymentResponseHashKey::resolve);
            let inherited_flag = inherited
                .as_ref()
                .and_then(EnablePaymentResponseHash::resolve);
            let key = payload
                .key()
                .cloned()
                .or(inherited_key)
                .unwrap_or_else(generate_hash_key);
            let flag = payload.pending_flag().or(inherited_flag).unwrap_or(true);
            payload.set_key(Some(key));
            payload.set_flag(flag);
            Ok(())
        }
        (WriteKind::Create, Caller::Client) => default_enable_flag(payload, env),
        (WriteKind::Update, _) => Ok(()),
    }
}

#[cfg(feature = "v1")]
pub fn default_enable_flag<R: HashKeyFields>(
    payload: &mut R,
    env: &HookEnv<'_>,
) -> Result<(), HookError> {
    match env.change.kind {
        WriteKind::Create => {
            payload.set_flag(true);
            Ok(())
        }
        WriteKind::Update => Ok(()),
    }
}

#[cfg(feature = "v1")]
fn stored_profile_has_webhook_url(layers: &Layers<'_>) -> bool {
    layers.profile.is_some_and(|profile| {
        profile
            .webhook_details
            .as_ref()
            .is_some_and(|details| details.webhook_url.is_some())
    })
}

#[cfg(feature = "v1")]
fn profile_holds_key(layers: &Layers<'_>) -> bool {
    layers
        .profile
        .is_some_and(|profile| profile.payment_response_hash_key.is_some())
}

#[cfg(feature = "v1")]
fn effective_key_exists(layers: &Layers<'_>) -> bool {
    effective_dimension(layers)
        .as_ref()
        .and_then(PaymentResponseHashKey::resolve)
        .is_some()
}

#[cfg(feature = "v1")]
pub fn require_key_for_webhook_url<R: HashKeyFields>(
    payload: &mut R,
    env: &HookEnv<'_>,
) -> Result<(), HookError> {
    match WebhookKeyNeed::of(payload, &env.layers) {
        WebhookKeyNeed::NotNeeded => Ok(()),
        WebhookKeyNeed::Needed => require_effective_key::<R>(env),
    }
}

#[cfg(feature = "v1")]
enum WebhookKeyNeed {
    Needed,
    NotNeeded,
}

#[cfg(feature = "v1")]
impl WebhookKeyNeed {
    fn of<R: HashKeyFields>(payload: &R, layers: &Layers<'_>) -> Self {
        let configures_url = payload.has_webhook_url() || stored_profile_has_webhook_url(layers);
        let supplies_key = payload.key().is_some() || profile_holds_key(layers);
        match payload.touches_webhook_details() && configures_url && !supplies_key {
            true => Self::Needed,
            false => Self::NotNeeded,
        }
    }
}

#[cfg(feature = "v1")]
fn require_effective_key<R: HashKeyFields>(env: &HookEnv<'_>) -> Result<(), HookError> {
    match MerchantLayer::of(&env.layers) {
        MerchantLayer::Absent => match MerchantExpectation::of::<R>(env.change.kind) {
            MerchantExpectation::Expected => Err(HookError::missing_layer("merchant")),
            MerchantExpectation::NotExpected => require_resolvable_key(&env.layers),
        },
        MerchantLayer::Present(_) => require_resolvable_key(&env.layers),
    }
}

#[cfg(feature = "v1")]
fn require_resolvable_key(layers: &Layers<'_>) -> Result<(), HookError> {
    match effective_key_exists(layers) {
        true => Ok(()),
        false => Err(HookError::invalid_request(WEBHOOK_REQUIRES_KEY_MESSAGE)),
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
    async fn run(&self) -> RouterResult<Secret<String>> {
        let key = generate_hash_key();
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

        match profile.payment_response_hash_key {
            Some(_) => Err(self.target.already_set()),
            None => db
                .update_profile_by_profile_id(
                    key_store,
                    profile,
                    domain::ProfileUpdate::PaymentResponseHashKeyUpdate {
                        payment_response_hash_key: key.clone(),
                    },
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to store the payment response hash key for the profile")
                .map(|_| ()),
        }
    }

    async fn set_for_merchant(
        &self,
        merchant_id: &common_utils::id_type::MerchantId,
        key: &Secret<String>,
    ) -> RouterResult<()> {
        match self.processor.get_account().payment_response_hash_key {
            Some(_) => Err(self.target.already_set()),
            None => self
                .state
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
                .map(|_| ()),
        }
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
