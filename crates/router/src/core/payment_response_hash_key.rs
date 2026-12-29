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
    reject_request_field!(requested_key.is_some(), "payment_response_hash_key");
    reject_request_field!(requested_flag.is_some(), "enable_payment_response_hash");
    Ok(())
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
    fn inherits_from_merchant() -> bool;
}

#[cfg(feature = "v1")]
macro_rules! impl_hash_key_fields {
    ($($payload:ty => $inherits:expr),+ $(,)?) => {
        $(
            impl HashKeyFields for $payload {
                fn inherits_from_merchant() -> bool {
                    $inherits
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
    diesel_models::business_profile::ProfileNew => true,
    diesel_models::business_profile::ProfileUpdateInternal => true,
    diesel_models::merchant_account::MerchantAccountNew => false,
    diesel_models::merchant_account::MerchantAccountUpdateInternal => false,
);

#[cfg(feature = "v1")]
fn generate_hash_key() -> Secret<String> {
    Secret::new(common_utils::crypto::generate_cryptographically_secure_random_string(64))
}

#[cfg(feature = "v1")]
fn inherited_dimension<'a, R: HashKeyFields>(
    layers: &Layers<'a>,
) -> Result<Option<MerPro<'a>>, HookError> {
    match (layers.merchant, R::inherits_from_merchant()) {
        (Some(merchant), _) => Ok(Some(MerPro::Merchant { merchant })),
        (None, true) => Err(HookError::missing_layer("merchant")),
        (None, false) => Ok(None),
    }
}

#[cfg(feature = "v1")]
fn effective_dimension<'a>(layers: &Layers<'a>) -> Option<MerPro<'a>> {
    match (layers.merchant, layers.profile) {
        (Some(merchant), Some(profile)) => Some(MerPro::Profile { merchant, profile }),
        (Some(merchant), None) => Some(MerPro::Merchant { merchant }),
        (None, _) => None,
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
fn merchant_layer_expected<R: HashKeyFields>(kind: WriteKind) -> bool {
    R::inherits_from_merchant() || kind == WriteKind::Update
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
    if !payload.touches_webhook_details() {
        return Ok(());
    }
    let configures_url = payload.has_webhook_url() || stored_profile_has_webhook_url(&env.layers);
    if !configures_url || payload.key().is_some() || profile_holds_key(&env.layers) {
        return Ok(());
    }
    match (
        env.layers.merchant,
        merchant_layer_expected::<R>(env.change.kind),
    ) {
        (None, true) => Err(HookError::missing_layer("merchant")),
        _ if effective_key_exists(&env.layers) => Ok(()),
        _ => Err(HookError::invalid_request(WEBHOOK_REQUIRES_KEY_MESSAGE)),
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
    use common_utils::errors::ValidationError;
    use hyperswitch_domain_models::versioning::{
        ChangeContext, HookResolver, VersionDimension, WriteContext,
    };
    use storage_impl::behaviour::UpdateConversion;

    use super::*;
    use crate::services::api_version::changes::TimeMachine;

    struct StubPayload {
        key: Option<Secret<String>>,
        touches_webhook: bool,
        has_url: bool,
    }

    impl HashKeyFields for StubPayload {
        fn key(&self) -> Option<&Secret<String>> {
            self.key.as_ref()
        }

        fn set_key(&mut self, key: Option<Secret<String>>) {
            self.key = key;
        }

        fn pending_flag(&self) -> Option<bool> {
            None
        }

        fn set_flag(&mut self, _flag: bool) {}

        fn touches_webhook_details(&self) -> bool {
            self.touches_webhook
        }

        fn has_webhook_url(&self) -> bool {
            self.has_url
        }

        fn inherits_from_merchant() -> bool {
            true
        }
    }

    fn run_webhook_rule(payload: &mut StubPayload) -> Result<(), HookError> {
        let change = ChangeContext {
            caller: Caller::Server,
            kind: WriteKind::Update,
        };
        let env = HookEnv {
            change: &change,
            layers: Layers::none(),
        };
        require_key_for_webhook_url(payload, &env)
    }

    #[test]
    fn webhook_url_without_merchant_layer_fails_loudly() {
        let mut payload = StubPayload {
            key: None,
            touches_webhook: true,
            has_url: true,
        };
        assert!(matches!(
            run_webhook_rule(&mut payload),
            Err(HookError::MissingLayer { layer: "merchant" })
        ));
    }

    #[test]
    fn rename_only_without_merchant_layer_succeeds() {
        let mut payload = StubPayload {
            key: None,
            touches_webhook: false,
            has_url: false,
        };
        assert!(run_webhook_rule(&mut payload).is_ok());
    }

    #[test]
    fn webhook_url_with_supplied_key_needs_no_merchant_layer() {
        let mut payload = StubPayload {
            key: Some(Secret::new("k".repeat(40))),
            touches_webhook: true,
            has_url: true,
        };
        assert!(run_webhook_rule(&mut payload).is_ok());
    }

    fn write_contexts() -> Vec<(&'static str, WriteContext)> {
        let request = |date: Option<time::Date>, caller: Caller| {
            WriteContext::from_plan(TimeMachine.resolve(VersionDimension::Request { date, caller }))
        };
        vec![
            ("2021 server", request(None, Caller::Server)),
            (
                "2027 server",
                request(Some(time::macros::date!(2027 - 01 - 01)), Caller::Server),
            ),
            (
                "2027 client",
                request(Some(time::macros::date!(2027 - 01 - 01)), Caller::Client),
            ),
            (
                "internal",
                WriteContext::from_plan(TimeMachine.resolve(VersionDimension::Internal)),
            ),
        ]
    }

    fn merchant_free_profile_updates() -> Vec<(&'static str, domain::ProfileUpdate)> {
        vec![
            (
                "routing update",
                domain::ProfileUpdate::RoutingAlgorithmUpdate {
                    routing_algorithm: None,
                    payout_routing_algorithm: None,
                    three_ds_decision_rule_algorithm: None,
                },
            ),
            (
                "profile acquirer update",
                domain::ProfileUpdate::AcquirerConfigBucketUpdate {
                    acquirer_config_map: None,
                },
            ),
            (
                "hierarchical resources update (apple pay)",
                domain::ProfileUpdate::ApplePayCertificateCacheUpdate {
                    apple_pay_certificates: None,
                    apple_pay_certificates_encrypted: None,
                },
            ),
            (
                "hierarchical resources update (google pay)",
                domain::ProfileUpdate::GooglePayDecryptionConfigUpdate {
                    google_pay_decryption_config: None,
                    google_pay_decryption_config_encrypted: None,
                },
            ),
            (
                "hash key generate",
                domain::ProfileUpdate::PaymentResponseHashKeyUpdate {
                    payment_response_hash_key: Secret::new("k".repeat(64)),
                },
            ),
            (
                "default routing fallback update",
                domain::ProfileUpdate::DefaultRoutingFallbackUpdate {
                    default_fallback_routing: None,
                },
            ),
            (
                "extended card info update",
                domain::ProfileUpdate::ExtendedCardInfoUpdate {
                    is_extended_card_info_enabled: true,
                },
            ),
            (
                "connector agnostic mit update",
                domain::ProfileUpdate::ConnectorAgnosticMitUpdate {
                    is_connector_agnostic_mit_enabled: true,
                },
            ),
        ]
    }

    #[test]
    fn profile_updates_that_never_touch_webhook_details_succeed_without_a_merchant() {
        for (context_name, context) in write_contexts() {
            for (update_name, update) in merchant_free_profile_updates() {
                let result = <domain::Profile as UpdateConversion>::convert_update(
                    update,
                    &context,
                    Layers::none(),
                );
                assert!(
                    result.is_ok(),
                    "{update_name} must succeed without a merchant under {context_name}"
                );
            }
        }
    }

    #[test]
    fn merchant_updates_that_never_touch_webhook_details_succeed_without_a_merchant() {
        for (context_name, context) in write_contexts() {
            let updates = vec![
                domain::MerchantAccountUpdate::PaymentResponseHashKeyUpdate {
                    payment_response_hash_key: Secret::new("k".repeat(64)),
                },
                domain::MerchantAccountUpdate::ModifiedAtUpdate,
                domain::MerchantAccountUpdate::UnsetDefaultProfile,
            ];
            for update in updates {
                let result = <domain::MerchantAccount as UpdateConversion>::convert_update(
                    update,
                    &context,
                    Layers::none(),
                );
                assert!(
                    result.is_ok(),
                    "merchant update must succeed without a merchant under {context_name}"
                );
            }
        }
    }

    fn webhook_details(url: Option<&str>) -> diesel_models::business_profile::WebhookDetails {
        diesel_models::business_profile::WebhookDetails {
            webhook_version: None,
            webhook_username: None,
            webhook_password: None,
            webhook_url: url.map(|url| Secret::new(url.to_string())),
            payment_created_enabled: None,
            payment_succeeded_enabled: None,
            payment_failed_enabled: None,
            payment_statuses_enabled: None,
            refund_statuses_enabled: None,
            payout_statuses_enabled: None,
            dispute_statuses_enabled: None,
            mandate_statuses_enabled: None,
            invoice_statuses_enabled: None,
            multiple_webhooks_list: None,
        }
    }

    fn general_profile_update(
        webhook_details: Option<diesel_models::business_profile::WebhookDetails>,
        payment_response_hash_key: Option<Secret<String>>,
        profile_name: Option<String>,
    ) -> domain::ProfileUpdate {
        domain::ProfileUpdate::Update(Box::new(domain::ProfileGeneralUpdate {
            profile_name,
            return_url: None,
            enable_payment_response_hash: None,
            payment_response_hash_key,
            redirect_to_merchant_with_http_post: None,
            webhook_details,
            metadata: None,
            routing_algorithm: None,
            intent_fulfillment_time: None,
            frm_routing_algorithm: None,
            payout_routing_algorithm: None,
            applepay_verified_domains: None,
            payment_link_config: None,
            session_expiry: None,
            authentication_connector_details: None,
            payout_link_config: None,
            extended_card_info_config: None,
            use_billing_as_payment_method_billing: None,
            collect_shipping_details_from_wallet_connector: None,
            collect_billing_details_from_wallet_connector: None,
            is_connector_agnostic_mit_enabled: None,
            outgoing_webhook_custom_http_headers: None,
            always_collect_billing_details_from_wallet_connector: None,
            always_collect_shipping_details_from_wallet_connector: None,
            always_request_extended_authorization: None,
            tax_connector_id: None,
            is_tax_connector_enabled: None,
            is_l2_l3_enabled: None,
            dynamic_routing_algorithm: None,
            is_network_tokenization_enabled: None,
            is_auto_retries_enabled: None,
            max_auto_retries_enabled: None,
            is_click_to_pay_enabled: None,
            authentication_product_ids: None,
            card_testing_guard_config: None,
            card_testing_secret_key: None,
            is_clear_pan_retries_enabled: None,
            force_3ds_challenge: None,
            is_debit_routing_enabled: None,
            merchant_business_country: None,
            is_iframe_redirection_enabled: None,
            is_pre_network_tokenization_enabled: None,
            merchant_category_code: None,
            merchant_country_code: None,
            dispute_polling_interval: None,
            is_manual_retry_enabled: None,
            auto_fallback_capture_method: None,
            always_enable_overcapture: None,
            is_external_vault_enabled: None,
            external_vault_connector_details: None,
            billing_processor_id: None,
            surcharge_connector_details: None,
            network_tokenization_credentials: None,
            payment_method_blocking: None,
        }))
    }

    #[test]
    fn profile_update_with_webhook_url_and_no_merchant_fails_with_missing_layer() {
        for (context_name, context) in write_contexts() {
            let update = general_profile_update(
                Some(webhook_details(Some("https://example.com/hook"))),
                None,
                None,
            );
            let result = <domain::Profile as UpdateConversion>::convert_update(
                update,
                &context,
                Layers::none(),
            );
            let missing_layer = result.err().is_some_and(|report| {
                matches!(
                    report.current_context(),
                    ValidationError::MissingWriteLayer { layer } if layer == "merchant"
                )
            });
            assert!(
                missing_layer,
                "webhook url without a merchant must raise MissingWriteLayer under {context_name}"
            );
        }
    }

    #[test]
    fn rename_only_profile_update_succeeds_without_a_merchant() {
        for (context_name, context) in write_contexts() {
            let update = general_profile_update(None, None, Some("renamed".to_string()));
            let result = <domain::Profile as UpdateConversion>::convert_update(
                update,
                &context,
                Layers::none(),
            );
            assert!(
                result.is_ok(),
                "rename-only update must succeed without a merchant under {context_name}"
            );
        }
    }

    #[test]
    fn profile_update_with_webhook_url_and_supplied_key_needs_no_merchant() {
        for (context_name, context) in write_contexts() {
            let update = general_profile_update(
                Some(webhook_details(Some("https://example.com/hook"))),
                Some(Secret::new("k".repeat(40))),
                None,
            );
            let result = <domain::Profile as UpdateConversion>::convert_update(
                update,
                &context,
                Layers::none(),
            );
            assert!(
                result.is_ok(),
                "webhook url with a payload key must succeed under {context_name}"
            );
        }
    }
}
