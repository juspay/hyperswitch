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
use router_env::Flow;

#[cfg(feature = "v1")]
use crate::{
    core::errors::{self, RouterResponse, RouterResult, StorageErrorExt},
    reject_request_field,
    routes::SessionState,
    services::{
        api_version::{ChangeContext, ConditionFlow, Era},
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOrigin {
    Absent,
    Supplied,
    Inherited,
    Generated,
}

#[cfg(feature = "v1")]
#[derive(Debug)]
pub struct HashKeyDraft {
    pub key: Option<Secret<String>>,
    pub key_origin: KeyOrigin,
    pub enable_flag: Option<bool>,
    pub webhook_details: Option<diesel_models::business_profile::WebhookDetails>,
}

#[cfg(feature = "v1")]
impl HashKeyDraft {
    pub fn new(
        key: Option<Secret<String>>,
        enable_flag: Option<bool>,
        webhook_details: Option<diesel_models::business_profile::WebhookDetails>,
    ) -> Self {
        let key_origin = match key.is_some() {
            true => KeyOrigin::Supplied,
            false => KeyOrigin::Absent,
        };
        Self {
            key,
            key_origin,
            enable_flag,
            webhook_details,
        }
    }
}

#[cfg(feature = "v1")]
#[derive(Debug)]
pub struct HashKeyLoaded {
    pub merchant_key: Option<Secret<String>>,
    pub profile_key: Option<Secret<String>>,
    pub merchant_enable_flag: bool,
}

#[cfg(feature = "v1")]
impl HashKeyLoaded {
    pub fn for_merchant_create() -> Self {
        Self {
            merchant_key: None,
            profile_key: None,
            merchant_enable_flag: true,
        }
    }

    pub fn for_merchant(merchant_account: &domain::MerchantAccount) -> Self {
        Self {
            merchant_key: merchant_account.payment_response_hash_key.clone(),
            profile_key: None,
            merchant_enable_flag: merchant_account.enable_payment_response_hash,
        }
    }

    pub fn for_profile(
        merchant_account: &domain::MerchantAccount,
        profile: &domain::Profile,
    ) -> Self {
        Self {
            profile_key: profile.payment_response_hash_key.clone(),
            ..Self::for_merchant(merchant_account)
        }
    }
}

#[cfg(feature = "v1")]
macro_rules! hash_key_condition_flow {
    ($marker:ident, $flow:expr) => {
        pub struct $marker;

        impl ConditionFlow for $marker {
            const FLOW: Flow = $flow;
            type Draft = HashKeyDraft;
            type Loaded = HashKeyLoaded;
        }
    };
}

#[cfg(feature = "v1")]
hash_key_condition_flow!(MerchantCreateFlow, Flow::MerchantsAccountCreate);
#[cfg(feature = "v1")]
hash_key_condition_flow!(MerchantUpdateFlow, Flow::MerchantsAccountUpdate);
#[cfg(feature = "v1")]
hash_key_condition_flow!(ProfileCreateFlow, Flow::ProfileCreate);
#[cfg(feature = "v1")]
hash_key_condition_flow!(ProfileUpdateFlow, Flow::ProfileUpdate);

#[cfg(feature = "v1")]
pub fn resolve_hash_key_on_create(
    draft: &mut HashKeyDraft,
    loaded: &HashKeyLoaded,
    context: &ChangeContext,
) -> RouterResult<()> {
    match context.era {
        Era::Legacy => {
            let (key, key_origin) = match (draft.key.take(), loaded.merchant_key.clone()) {
                (Some(supplied), _) => (supplied, KeyOrigin::Supplied),
                (None, Some(inherited)) => (inherited, KeyOrigin::Inherited),
                (None, None) => (
                    Secret::new(
                        common_utils::crypto::generate_cryptographically_secure_random_string(64),
                    ),
                    KeyOrigin::Generated,
                ),
            };
            draft.key = Some(key);
            draft.key_origin = key_origin;
            draft.enable_flag = Some(draft.enable_flag.unwrap_or(loaded.merchant_enable_flag));
        }
        Era::Current => {
            draft.key = None;
            draft.key_origin = KeyOrigin::Absent;
            draft.enable_flag = Some(true);
        }
    }
    Ok(())
}

#[cfg(feature = "v1")]
pub fn require_key_for_webhook_url(
    draft: &mut HashKeyDraft,
    loaded: &HashKeyLoaded,
    _context: &ChangeContext,
) -> RouterResult<()> {
    let configures_webhook_url = draft
        .webhook_details
        .as_ref()
        .is_some_and(|details| details.webhook_url.is_some());
    let key_exists =
        draft.key.is_some() || loaded.profile_key.is_some() || loaded.merchant_key.is_some();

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

#[cfg(all(test, feature = "v1"))]
mod tests {
    use actix_web::http::header::HeaderMap;
    use hyperswitch_masking::PeekInterface;

    use super::*;
    use crate::services::api_version::{
        changes::CHANGES, run_conditions, ApiVersionContext, CallerKind,
    };

    fn legacy() -> ApiVersionContext {
        ApiVersionContext::new(&HeaderMap::new(), CallerKind::Server)
    }

    fn current() -> ApiVersionContext {
        ApiVersionContext::new(&HeaderMap::new(), CallerKind::Client)
    }

    fn key(value: &str) -> Option<Secret<String>> {
        Some(Secret::new(value.to_string()))
    }

    fn webhook_details() -> Option<diesel_models::business_profile::WebhookDetails> {
        serde_json::from_value(serde_json::json!({
            "webhook_url": "https://merchant.example.com/hook"
        }))
        .ok()
    }

    fn loaded(
        merchant_key: Option<Secret<String>>,
        profile_key: Option<Secret<String>>,
    ) -> HashKeyLoaded {
        HashKeyLoaded {
            merchant_key,
            profile_key,
            merchant_enable_flag: false,
        }
    }

    fn conditioned<F: ConditionFlow<Draft = HashKeyDraft, Loaded = HashKeyLoaded>>(
        context: &ApiVersionContext,
        draft: HashKeyDraft,
        loaded: HashKeyLoaded,
    ) -> RouterResult<HashKeyDraft> {
        run_conditions::<F>(CHANGES, context, draft, loaded).map(|result| result.into_draft())
    }

    #[test]
    fn supplied_key_is_kept_in_the_older_era() {
        let draft = conditioned::<ProfileCreateFlow>(
            &legacy(),
            HashKeyDraft::new(key("supplied-key"), Some(true), None),
            loaded(key("merchant-key"), None),
        )
        .expect("conditioned");

        assert_eq!(draft.key_origin, KeyOrigin::Supplied);
        assert_eq!(
            draft.key.as_ref().map(|key| key.peek().as_str()),
            Some("supplied-key")
        );
        assert_eq!(draft.enable_flag, Some(true));
    }

    #[test]
    fn missing_key_is_generated_in_the_older_era() {
        let draft = conditioned::<MerchantCreateFlow>(
            &legacy(),
            HashKeyDraft::new(None, None, None),
            HashKeyLoaded::for_merchant_create(),
        )
        .expect("conditioned");

        assert_eq!(draft.key_origin, KeyOrigin::Generated);
        assert_eq!(draft.key.as_ref().map(|key| key.peek().len()), Some(64));
        assert_eq!(draft.enable_flag, Some(true));
    }

    #[test]
    fn merchant_key_is_inherited_by_a_profile_in_the_older_era() {
        let draft = conditioned::<ProfileCreateFlow>(
            &legacy(),
            HashKeyDraft::new(None, None, None),
            loaded(key("merchant-key"), None),
        )
        .expect("conditioned");

        assert_eq!(draft.key_origin, KeyOrigin::Inherited);
        assert_eq!(
            draft.key.as_ref().map(|key| key.peek().as_str()),
            Some("merchant-key")
        );
        assert_eq!(draft.enable_flag, Some(false));
    }

    #[test]
    fn newer_era_leaves_the_key_empty_and_enables_the_flag() {
        let draft = conditioned::<ProfileCreateFlow>(
            &current(),
            HashKeyDraft::new(None, None, None),
            loaded(key("merchant-key"), None),
        )
        .expect("conditioned");

        assert_eq!(draft.key_origin, KeyOrigin::Absent);
        assert!(draft.key.is_none());
        assert_eq!(draft.enable_flag, Some(true));
    }

    #[test]
    fn webhook_url_without_any_key_is_rejected_on_create_and_update() {
        for context in [legacy(), current()] {
            let profile_update = conditioned::<ProfileUpdateFlow>(
                &context,
                HashKeyDraft::new(None, None, webhook_details()),
                loaded(None, None),
            );
            assert!(profile_update.is_err());

            let merchant_update = conditioned::<MerchantUpdateFlow>(
                &context,
                HashKeyDraft::new(None, None, webhook_details()),
                loaded(None, None),
            );
            assert!(merchant_update.is_err());
        }

        let merchant_create = conditioned::<MerchantCreateFlow>(
            &current(),
            HashKeyDraft::new(None, None, webhook_details()),
            HashKeyLoaded::for_merchant_create(),
        );
        assert!(merchant_create.is_err());
    }

    #[test]
    fn webhook_url_with_only_a_merchant_key_is_accepted() {
        let profile_create = conditioned::<ProfileCreateFlow>(
            &current(),
            HashKeyDraft::new(None, None, webhook_details()),
            loaded(key("merchant-key"), None),
        );
        assert!(profile_create.is_ok());

        let profile_update = conditioned::<ProfileUpdateFlow>(
            &current(),
            HashKeyDraft::new(None, None, webhook_details()),
            loaded(key("merchant-key"), None),
        );
        assert!(profile_update.is_ok());
    }

    #[test]
    fn update_that_leaves_the_stored_profile_key_in_place_keeps_the_webhook_valid() {
        let profile_update = conditioned::<ProfileUpdateFlow>(
            &current(),
            HashKeyDraft::new(None, None, webhook_details()),
            loaded(None, key("profile-key")),
        );
        assert!(profile_update.is_ok());
    }
}
