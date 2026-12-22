use std::collections::{HashMap, HashSet};

use api_models::webhooks::IncomingWebhookEvent;
use common_enums::{self, connector_enums};
use external_services::superposition;
use hyperswitch_domain_models::ip_range::AllowedIpRange;
use scheduler::consumer::types::process_data::RetryMapping;

use super::{dimension_state, fetch_db_config_for_dimensions, ConfigContext, DatabaseBackedConfig};
use crate::{
    consts::superposition as superposition_consts, db::StorageInterface,
    types::payment_methods as pm_types, utils::id_type,
};

/// Macro to generate config struct and superposition::Config trait implementation.
/// Note: Manually implement `DatabaseBackedConfig` for the config struct:
/// The `fetch_db` method is provided by the default implementation in DatabaseBackedConfig.
///
/// # Targeting Key
///
/// In Superposition, a **targeting key** is the identifier used to assign a user/entity
/// to a specific experiment variant during traffic splitting. When an experiment is running
/// (e.g., testing a new config value vs the old one), Superposition uses the targeting key
/// to deterministically decide which variant a given entity sees.
///
/// The same targeting key value will always resolve to the same variant, ensuring
/// consistent behavior for a given entity across requests.
///
/// ## How to Select a Targeting Key
///
/// The targeting key should be the **most granular entity that should have a consistent
/// experiment experience**:
///
/// - Use **`CustomerId`** when the config affects customer-facing behavior.
///   This ensures the same customer always sees the same variant
///   across multiple payments and sessions.
///
/// - Use **`PaymentId`** when there is no customer context involved, or when the config
///   decision is per-payment (e.g., proxy payment flows). Each payment will independently
///   resolve to a variant.
///
/// As a rule of thumb: pick the entity whose experience should remain stable throughout
/// the experiment.
macro_rules! config {
    // Object config variant (with object = true)
    (
        superposition_key = $key:ident,
        output = $output:ty,
        default = $default:expr,
        object = true,
        requires = $requirement:ty,
        targeting_key = $targeting_type:ty
    ) => {
        paste::paste! {
            pub struct [<$key:camel>];

            impl superposition::Config for [<$key:camel>] {
                type Output = serde_json::Value;
                type TargetingKey = $targeting_type;
                const SUPERPOSITION_KEY: &'static str = superposition_consts::$key;
                fn default_value() -> Self::Output {
                    serde_json::to_value(&$default).expect("Failed to serialize default")
                }
            }

            impl $requirement {
                pub async fn [<get_ $key:lower>](
                    &self,
                    storage: &dyn StorageInterface,
                    superposition_client: &superposition::SuperpositionClient,
                    targeting_key: Option<&$targeting_type>,
                ) -> $output {
                    // Fetch JSON and convert to $output using the conversion function
                    crate::core::configs::fetch_db_config_for_objects::<[<$key:camel>], $output>(
                        storage, superposition_client, self, targeting_key
                    ).await
                }
            }
        }
    };

    // String-enum config variant
    (
        superposition_key = $key:ident,
        output = $output:ty,
        default = $default:expr,
        string_enum = true,
        requires = $requirement:ty,
        targeting_key = $targeting_type:ty
    ) => {
        paste::paste! {
            pub struct [<$key:camel>];

            impl superposition::Config for [<$key:camel>] {
                type Output = String;
                type TargetingKey = $targeting_type;
                const SUPERPOSITION_KEY: &'static str = superposition_consts::$key;
                fn default_value() -> Self::Output {
                    $default.to_string()
                }
            }

            impl $requirement {
                pub async fn [<get_ $key:lower>](
                    &self,
                    storage: &dyn StorageInterface,
                    superposition_client: &superposition::SuperpositionClient,
                    targeting_key: Option<&$targeting_type>,
                ) -> $output {
                    crate::core::configs::fetch_db_config_for_string_enum::<[<$key:camel>], $output>(
                        storage, superposition_client, self, targeting_key
                    )
                    .await
                    .unwrap_or($default)
                }
            }
        }
    };

    // Primitive config variant. Optional generics allow dimensions beyond `requires` to vary.
    (
        superposition_key = $key:ident,
        output = $output:ty,
        default = $default:expr,
        $(generics = [$($generic:ident),+],)?
        requires = $requirement:ty,
        targeting_key = $targeting_type:ty
    ) => {
        paste::paste! {
            pub struct [<$key:camel>];

            impl superposition::Config for [<$key:camel>] {
                type Output = $output;
                type TargetingKey = $targeting_type;
                const SUPERPOSITION_KEY: &'static str = superposition_consts::$key;
                fn default_value() -> Self::Output {
                    $default
                }
            }

            impl $(<$($generic),+>)? $requirement {
                pub async fn [<get_ $key:lower>](
                    &self,
                    storage: &dyn StorageInterface,
                    superposition_client: &superposition::SuperpositionClient,
                    targeting_key: Option<&$targeting_type>,
                ) -> $output {
                    fetch_db_config_for_dimensions::<[<$key:camel>]>(storage, superposition_client, self, targeting_key).await
                }
            }
        }
    };
}

/// Superposition-only override, scoped by processor merchant and payment method.
pub struct ShouldOverrideSetupFutureUsageToOffSession;

impl superposition::Config for ShouldOverrideSetupFutureUsageToOffSession {
    type Output = bool;
    type TargetingKey = id_type::MerchantId;
    const SUPERPOSITION_KEY: &'static str =
        superposition_consts::SHOULD_OVERRIDE_SETUP_FUTURE_USAGE_TO_OFF_SESSION;

    fn default_value() -> Self::Output {
        false
    }
}

config! {
    superposition_key = REQUIRES_CVV,
    output = bool,
    default = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for RequiresCvv {
    const KEY: &'static str = "requires_cvv";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = ALLOW_PAYMENT_METHOD_DATA_COLLECTION,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for AllowPaymentMethodDataCollection {
    const KEY: &'static str = "system.allow_payment_method_data_collection";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = IMPLICIT_CUSTOMER_UPDATE,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ImplicitCustomerUpdate {
    const KEY: &'static str = "implicit_customer_update";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_provider_merchant_id()
            .map(|id| format!("{}_{}", id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = BLOCK_IMPLICIT_CUSTOMER_CREATION,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for BlockImplicitCustomerCreation {
    const KEY: &'static str = "block_implicit_customer_creation";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = USE_MERCHANT_REFERENCE_ID_AS_CUSTOMER_ID,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for UseMerchantReferenceIdAsCustomerId {
    const KEY: &'static str = "use_merchant_reference_id_as_customer_id";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

// Retained temporarily so merchants without a database value can fall back to
// their existing Superposition fingerprint secret during migration.
config! {
    superposition_key = FINGERPRINT_SECRET,
    output = String,
    default = String::new(),
    requires = dimension_state::DimensionsWithProcessorMerchantId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for FingerprintSecret {
    const KEY: &'static str = "fingerprint_secret";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = SHOULD_CALL_GSM,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldCallGsm {
    const KEY: &'static str = "should_call_gsm";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_PERFORM_ELIGIBILITY,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldPerformEligibility {
    const KEY: &'static str = "should_perform_eligibility";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_ENABLE_MIT_WITH_LIMITED_CARD_DATA,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for ShouldEnableMitWithLimitedCardData {
    const KEY: &'static str = "should_enable_mit_with_limited_card_data";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_STORE_ELIGIBILITY_CHECK_DATA_FOR_AUTHENTICATION,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::AuthenticationId
}

impl DatabaseBackedConfig for ShouldStoreEligibilityCheckDataForAuthentication {
    const KEY: &'static str = "should_store_eligibility_check_data_for_authentication";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = ENABLE_EXTENDED_CARD_BIN,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for EnableExtendedCardBin {
    const KEY: &'static str = "enable_extended_card_bin";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|id| format!("{}_{}", id.get_string_repr(), Self::KEY))
    }
}

#[cfg(feature = "v2")]
config! {
    superposition_key = ENABLE_EXTENDED_DEVICE_PAN_BIN,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::GlobalCustomerId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for EnableExtendedDevicePanBin {
    const KEY: &'static str = "enable_extended_device_pan_bin";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|id| format!("{}_{}", id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = PAYMENT_BLOCKLIST_GUARD,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PaymentBlocklistGuard {
    const KEY: &'static str = "payment_blocklist_guard";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        // Retain the legacy merchant key used by the blocklist toggle API.
        dimensions
            .get_processor_merchant_id()
            .map(|id| id.get_blocklist_guard_key())
    }
}

// Keep an empty object as the application fallback during migration. The card testing guard
// runtime uses it to distinguish a missing Superposition config from an actual config, then
// falls back to the legacy business profile value.
config! {
    superposition_key = CARD_TESTING_GUARD_CONFIG,
    output = serde_json::Value,
    default = serde_json::json!({}),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndOrgIdAndProfileId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for CardTestingGuardConfig {
    const KEY: &'static str = "card_testing_guard_config";
}

// An empty resolved object uses business_profile.payment_link_config.
// Keep the raw object to distinguish {} before deserializing a non-empty override.
config! {
    superposition_key = PAYMENT_LINK_CONFIG,
    output = serde_json::Value,
    default = serde_json::json!({}),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndProfileId,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PaymentLinkConfig {
    const KEY: &'static str = "payment_link_config";
}

config! {
    superposition_key = SHOULD_ALLOW_PAYOUTS,
    output = bool,
    default = false,
    generics = [Pm, M, P, Cn, PRT, Ev, Pmt],
    requires = dimension_state::Dimensions<Pm, M, dimension_state::HasOrgId, P, Cn, PRT, Ev, Pmt>,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for ShouldAllowPayouts {
    const KEY: &'static str = "should_allow_payouts";
}

config! {
    superposition_key = SHOULD_ALLOW_REVIEW_FLOW,
    output = bool,
    default = false,
    generics = [Pm, M, P, Cn, PRT, Ev, Pmt],
    requires = dimension_state::Dimensions<Pm, M, dimension_state::HasOrgId, P, Cn, PRT, Ev, Pmt>,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for ShouldAllowReviewFlow {
    const KEY: &'static str = "should_allow_review_flow";
}

config! {
    superposition_key = GSM_PAYOUT_CALL,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndPayoutRetryType,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for GsmPayoutCall {
    const KEY: &'static str = "gsm_payout_call";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .and_then(|merchant_id| {
                dimensions
                    .get_payout_retry_type()
                    .map(|retry_type| match retry_type {
                        common_enums::PayoutRetryType::SingleConnector => format!(
                            "should_call_gsm_single_connector_payout_{}",
                            merchant_id.get_string_repr()
                        ),
                        common_enums::PayoutRetryType::MultiConnector => format!(
                            "should_call_gsm_multiple_connector_payout_{}",
                            merchant_id.get_string_repr()
                        ),
                    })
            })
    }
}

config! {
    superposition_key = SHOULD_DISABLE_VAULT_TOKENIZATION,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldDisableVaultTokenization {
    const KEY: &'static str = "should_disable_vault_tokenization";

    fn db_keys(dimensions: &impl dimension_state::DimensionsBase) -> Vec<Option<String>> {
        vec![
            dimensions
                .get_organization_id()
                .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr())),
            dimensions
                .get_processor_merchant_id()
                .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr())),
        ]
    }
}

config! {
    superposition_key = SHOULD_ENABLE_AUTHENTICATION_SERVICE,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldEnableAuthenticationService {
    const KEY: &'static str = "should_enable_authentication_service";

    fn db_keys(dimensions: &impl dimension_state::DimensionsBase) -> Vec<Option<String>> {
        vec![
            dimensions
                .get_organization_id()
                .map(|id| id.get_authentication_service_eligible_key()),
            dimensions
                .get_processor_merchant_id()
                .map(|id| id.get_authentication_service_eligible_key()),
        ]
    }
}

#[cfg(feature = "v2")]
config! {
    superposition_key = SHOULD_RETURN_RAW_PAYMENT_METHOD_DETAILS,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantId,
    targeting_key = id_type::GlobalCustomerId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for ShouldReturnRawPaymentMethodDetails {
    const KEY: &'static str = "should_return_raw_payment_method_details";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_provider_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_CALL_PM_MODULAR_SERVICE,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldCallPmModularService {
    const KEY: &'static str = "should_call_pm_modular_service";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = PAYMENT_METHOD_INTEGRATION_TYPE,
    output = pm_types::PaymentMethodIntegrationType,
    default = pm_types::PaymentMethodIntegrationType::VaultThenPay,
    string_enum = true,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for PaymentMethodIntegrationType {
    const KEY: &'static str = "payment_method_integration_type";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_SCHEDULE_MODULAR_FORWARD_COMPAT,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldScheduleModularForwardCompat {
    const KEY: &'static str = "should_schedule_modular_forward_compat";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_provider_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_SCHEDULE_MODULAR_BACKWARD_COMPAT,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldScheduleModularBackwardCompat {
    const KEY: &'static str = "should_schedule_modular_backward_compat";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_provider_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_TRIGGER_BACKWARDS_COMPATIBILITY_INLINE,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldTriggerBackwardsCompatibilityInline {
    const KEY: &'static str = "should_trigger_backwards_compatibility_inline";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_provider_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_TRIGGER_FINGERPRINT_MIGRATION,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldTriggerFingerprintMigration {
    const KEY: &'static str = "should_trigger_fingerprint_migration";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_provider_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_GENERATE_MERCHANT_SCOPED_PAYMENT_METHOD_FINGERPRINT,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldGenerateMerchantScopedPaymentMethodFingerprint {
    const KEY: &'static str = "should_generate_merchant_scoped_payment_method_fingerprint";
}

config! {
    superposition_key = NETWORK_TOKEN_FETCH_TIMEOUT_IN_SECS,
    output = u32,
    default = 4,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for NetworkTokenFetchTimeoutInSecs {
    const KEY: &'static str = "network_token_fetch_timeout_in_secs";

    // Global config: a single deployment-wide key, not scoped to any merchant.
    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        Some(Self::KEY.to_string())
    }
}

config! {
    superposition_key = SHOULD_PERFORM_SDK_VAULTING,
    output = bool,
    default = true,
    requires = dimension_state::DimensionsWithOrgId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for ShouldPerformSdkVaulting {
    const KEY: &'static str = "should_perform_sdk_vaulting";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = PAYOUT_TRACKER_MAPPING,
    output = RetryMapping,
    default = RetryMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndConnector,
    targeting_key = id_type::PayoutId
}

impl DatabaseBackedConfig for PayoutTrackerMapping {
    const KEY: &'static str = "payout_tracker_mapping";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        // The payout tracker mapping config has been directly implemented in superposition. So there would be no db fallback for it. Hence returning none here.
        None
    }
}

config! {
    superposition_key = CLIENT_SESSION_VALIDATION_ENABLED,
    output = bool,
    default = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for ClientSessionValidationEnabled {
    const KEY: &'static str = "client_session_validation_enabled";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SHOULD_PREFER_REQUEST_BILLING_OVER_SAVED_PM_BILLING,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for ShouldPreferRequestBillingOverSavedPmBilling {
    const KEY: &'static str = "should_prefer_request_billing_over_saved_pm_billing";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = MAX_AUTO_PAYOUT_RETRIES,
    output = u32,
    default = 0u32,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndPayoutRetryType,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for MaxAutoPayoutRetries {
    const KEY: &'static str = "max_auto_payout_retries";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .and_then(|merchant_id| {
                dimensions
                    .get_payout_retry_type()
                    .map(|retry_type| match retry_type {
                        common_enums::PayoutRetryType::SingleConnector => format!(
                            "max_auto_single_connector_payout_retries_enabled_{}",
                            merchant_id.get_string_repr()
                        ),
                        common_enums::PayoutRetryType::MultiConnector => format!(
                            "max_auto_multiple_connector_payout_retries_enabled_{}",
                            merchant_id.get_string_repr()
                        ),
                    })
            })
    }
}

config! {
    superposition_key = PAYOUT_MIN_AMOUNT,
    output = common_utils::types::MinorUnit,
    default = common_utils::types::MinorUnit::zero(),
    generics = [Pm, M, P, Cn, PRT, Ev, Pmt],
    requires = dimension_state::Dimensions<Pm, M, dimension_state::HasOrgId, P, Cn, PRT, Ev, Pmt>,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PayoutMinAmount {
    const KEY: &'static str = "payout_min_amount";
}

config! {
    superposition_key = PAYOUT_MAX_AMOUNT,
    output = common_utils::types::MinorUnit,
    default = common_utils::types::MinorUnit::new(crate::consts::MAX_ALLOWED_AMOUNT),
    generics = [Pm, M, P, Cn, PRT, Ev, Pmt],
    requires = dimension_state::Dimensions<Pm, M, dimension_state::HasOrgId, P, Cn, PRT, Ev, Pmt>,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PayoutMaxAmount {
    const KEY: &'static str = "payout_max_amount";
}

config! {
    superposition_key = POLL_CONFIG_EXTERNAL_THREE_DS,
    output = crate::types::PollConfig,
    default = crate::types::PollConfig::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PollConfigExternalThreeDs {
    const KEY: &'static str = "poll_config_external_three_ds";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_connector()
            .map(|connector| format!("{}_{}", Self::KEY, connector))
    }
}

config! {
    superposition_key = PT_MAPPING_OUTGOING_CONNECTOR_WEBHOOKS,
    output = scheduler::types::process_data::OutgoingWebhookRetryProcessTrackerMapping,
    default = scheduler::types::process_data::OutgoingWebhookRetryProcessTrackerMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for PtMappingOutgoingConnectorWebhooks {
    const KEY: &'static str = "pt_mapping_outgoing_connector_webhooks";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_connector()
            .map(|connector| format!("{}_{}", Self::KEY, connector))
    }
}

config! {
    superposition_key = PT_MAPPING_OUTGOING_WEBHOOKS,
    output = scheduler::types::process_data::OutgoingWebhookRetryProcessTrackerMapping,
    default = scheduler::types::process_data::OutgoingWebhookRetryProcessTrackerMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantId,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PtMappingOutgoingWebhooks {
    const KEY: &'static str = "pt_mapping_outgoing_webhooks";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        Some(Self::KEY.to_string())
    }
}

config! {
    superposition_key = PT_MAPPING_PCR_RETRIES,
    output = scheduler::types::process_data::RevenueRecoveryPaymentProcessTrackerMapping,
    default = scheduler::types::process_data::RevenueRecoveryPaymentProcessTrackerMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PtMappingPcrRetries {
    const KEY: &'static str = "pt_mapping_pcr_retries";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        Some(Self::KEY.to_string())
    }
}

config! {
    superposition_key = PT_MAPPING_ADAPTIVE_RETRIES,
    output = scheduler::types::process_data::RevenueRecoveryPaymentProcessTrackerMapping,
    default = scheduler::types::process_data::RevenueRecoveryPaymentProcessTrackerMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PtMappingAdaptiveRetries {
    const KEY: &'static str = "pt_mapping_adaptive_retries";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        Some(Self::KEY.to_string())
    }
}

config! {
    superposition_key = ADAPTIVE_RETRY_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for AdaptiveRetryEnabled {
    const KEY: &'static str = "adaptive_retry_enabled";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|merchant_id| format!("{}_{}", merchant_id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = CARD_SWITCHING_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for CardSwitchingEnabled {
    const KEY: &'static str = "card_switching_enabled";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|merchant_id| format!("{}_{}", merchant_id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = REVENUE_RECOVERY_AB_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for RevenueRecoveryAbEnabled {
    const KEY: &'static str = "revenue_recovery_ab_enabled";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|profile_id| format!("{}_{}", Self::KEY, profile_id.get_string_repr()))
    }
}

// Bucketed per invoice, so an experiment on this key moves a share of invoices to attempt-level
// assignment.
#[cfg(feature = "v2")]
config! {
    superposition_key = REVENUE_RECOVERY_ALGORITHM_ASSIGNMENT_LEVEL,
    output = common_enums::RevenueRecoveryAlgorithmAssignmentLevel,
    default = common_enums::RevenueRecoveryAlgorithmAssignmentLevel::Invoice,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
    targeting_key = id_type::GlobalPaymentId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for RevenueRecoveryAlgorithmAssignmentLevel {
    const KEY: &'static str = "revenue_recovery_algorithm_assignment_level";
}

// Unlike the other revenue recovery configs this one is bucketed: the targeting key is the
// invoice, so an experiment on this key splits traffic per invoice rather than per merchant.
#[cfg(feature = "v2")]
config! {
    superposition_key = REVENUE_RECOVERY_AB_ALGORITHM,
    output = common_enums::RevenueRecoveryABAlgorithm,
    default = common_enums::RevenueRecoveryABAlgorithm::SystematicKMaxAtScore,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
    targeting_key = id_type::GlobalPaymentId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for RevenueRecoveryAbAlgorithm {
    const KEY: &'static str = "revenue_recovery_ab_algorithm";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|profile_id| format!("{}_{}", Self::KEY, profile_id.get_string_repr()))
    }
}

#[cfg(feature = "v2")]
config! {
    superposition_key = REVENUE_RECOVERY_CLUSTER_LEVEL,
    output = common_enums::RevenueRecoveryClusterLevel,
    default = common_enums::RevenueRecoveryClusterLevel::Root,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorMerchantId,
    targeting_key = id_type::GlobalPaymentId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for RevenueRecoveryClusterLevel {
    const KEY: &'static str = "revenue_recovery_cluster_level";
}

#[cfg(feature = "v2")]
config! {
    superposition_key = REVENUE_RECOVERY_ATTEMPT_AB_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileIdAndRecoveryErrorCode,
    targeting_key = id_type::GlobalAttemptId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for RevenueRecoveryAttemptAbEnabled {
    const KEY: &'static str = "revenue_recovery_attempt_ab_enabled";
}

// Bucketed per failed attempt, so an experiment on this key splits traffic per retry decision.
#[cfg(feature = "v2")]
config! {
    superposition_key = REVENUE_RECOVERY_ATTEMPT_AB_ALGORITHM,
    output = common_enums::RevenueRecoveryABAlgorithm,
    default = common_enums::RevenueRecoveryABAlgorithm::SystematicKMaxAtScore,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileIdAndRecoveryErrorCode,
    targeting_key = id_type::GlobalAttemptId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for RevenueRecoveryAttemptAbAlgorithm {
    const KEY: &'static str = "revenue_recovery_attempt_ab_algorithm";
}

config! {
    superposition_key = RECOVERY_GRACE_PERIOD_DAYS,
    output = i64,
    default = 30,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for RecoveryGracePeriodDays {
    const KEY: &'static str = "recovery_grace_period_days";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|merchant_id| format!("{}_{}", merchant_id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = RECOVERY_MAX_RETRY_COUNT,
    output = i64,
    default = 15,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for RecoveryMaxRetryCount {
    const KEY: &'static str = "recovery_max_retry_count";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|merchant_id| format!("{}_{}", merchant_id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = RECOVERY_MAX_HYBRID_CASCADING_RETRY_COUNT,
    output = u32,
    default = 0,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for RecoveryMaxHybridCascadingRetryCount {
    const KEY: &'static str = "recovery_max_hybrid_cascading_retry_count";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = PT_MAPPING_PAYMENT_SYNC,
    output = scheduler::types::process_data::ConnectorPTMapping,
    default = scheduler::types::process_data::ConnectorPTMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PtMappingPaymentSync {
    const KEY: &'static str = "pt_mapping";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_connector()
            .map(|connector| format!("{}_{}", Self::KEY, connector))
    }
}

config! {
    superposition_key = PT_MAPPING_REFUND_SYNC,
    output = scheduler::types::process_data::ConnectorPTMapping,
    default = scheduler::types::process_data::ConnectorPTMapping::refund_default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PtMappingRefundSync {
    const KEY: &'static str = "pt_mapping_refund_sync";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_connector()
            .map(|connector| format!("{}_{}", Self::KEY, connector))
    }
}

config! {
    superposition_key = PT_MAPPING_DISPUTE_SYNC,
    output = scheduler::types::process_data::ConnectorPTMapping,
    default = scheduler::types::process_data::ConnectorPTMapping::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for PtMappingDisputeSync {
    const KEY: &'static str = "pt_mapping";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_connector()
            .map(|connector| format!("{}_{}", Self::KEY, connector))
    }
}

config! {
    superposition_key = ROUTING_RESULT_SOURCE,
    output = api_models::routing::RoutingResultSource,
    default = api_models::routing::RoutingResultSource::HyperswitchRouting,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for RoutingResultSource {
    const KEY: &'static str = "routing_result_source";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = THREEDS_ROUTING_REGION_UAS,
    output = common_enums::RoutingRegion,
    default = common_enums::RoutingRegion::Region1,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for ThreedsRoutingRegionUas {
    const KEY: &'static str = "threeds_routing_region_uas";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = INCOMING_WEBHOOK_DISABLED_EVENTS,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndConnectorAndWebhookEvent,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for IncomingWebhookDisabledEvents {
    const KEY: &'static str = "incoming_webhook_disabled_events";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .and_then(|merchant_id| {
                dimensions.get_connector().map(|connector| {
                    format!("whconf_{}_{}", merchant_id.get_string_repr(), connector)
                })
            })
    }

    fn parse_db_config(config_str: &str, context: Option<&ConfigContext>) -> Option<Self::Output>
    where
        Self::Output: super::ConfigType,
    {
        let disabled_events: HashSet<IncomingWebhookEvent> = serde_json::from_str(config_str)
            .inspect_err(|err| {
                router_env::logger::error!(
                    ?err,
                    "Failed to parse incoming_webhook_disabled_events list from db config"
                )
            })
            .ok()?;

        context
            .and_then(|ctx| ctx.get("incoming_webhook_events"))
            .and_then(|event_str| {
                serde_json::from_value::<IncomingWebhookEvent>(serde_json::Value::String(
                    event_str.to_string(),
                ))
                .inspect_err(|err| {
                    router_env::logger::error!(
                        ?err,
                        event = %event_str,
                        "Failed to parse incoming_webhook_event from context"
                    )
                })
                .ok()
            })
            .map(|event| disabled_events.contains(&event))
    }
}

// Superposition only, so it can be enabled per organization or merchant as their policies are verified.
config! {
    superposition_key = API_KEY_IP_RESTRICTION_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProviderMerchantIdAndOrgId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for ApiKeyIpRestrictionEnabled {
    const KEY: &'static str = "api_key_ip_restriction_enabled";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

/// Incoming webhook allowed IP ranges, keyed by connector.
pub type IncomingWebhookIpRangesConfig = HashMap<connector_enums::Connector, Vec<AllowedIpRange>>;

// An absent config defaults to an empty object; enabled, required checks reject missing ranges.
config! {
    superposition_key = INCOMING_WEBHOOK_ALLOWED_IP_RANGES,
    output = IncomingWebhookIpRangesConfig,
    default = serde_json::json!({}),
    object = true,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for IncomingWebhookAllowedIpRanges {
    const KEY: &'static str = "incoming_webhooks_allowed_ip_ranges";
}

config! {
    superposition_key = INCOMING_WEBHOOK_IP_VERIFICATION_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for IncomingWebhookIpVerificationEnabled {
    const KEY: &'static str = "incoming_webhook_ip_verification_enabled";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        // Keep the global kill switch in Superposition without a database fallback.
        None
    }
}

config! {
    superposition_key = INCOMING_WEBHOOK_MTLS_VERIFICATION_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithConnector,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for IncomingWebhookMtlsVerificationEnabled {
    const KEY: &'static str = "incoming_webhook_mtls_verification_enabled";
}

config! {
    superposition_key = UNVERIFIED_WEBHOOK_RATE_LIMIT_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithMerchantConnectorAccount,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for UnverifiedWebhookRateLimitEnabled {
    const KEY: &'static str = "unverified_webhook_rate_limit_enabled";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        // Unverified webhook rate limiting is configured only in superposition, so there is no db fallback.
        None
    }
}

config! {
    superposition_key = UNVERIFIED_WEBHOOK_RATE_LIMIT_WINDOW_IN_SECS,
    output = u32,
    default = 60u32,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for UnverifiedWebhookRateLimitWindowInSecs {
    const KEY: &'static str = "unverified_webhook_rate_limit_window_in_secs";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = UNVERIFIED_WEBHOOK_MERCHANT_RATE_LIMIT,
    output = u32,
    default = 60u32,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for UnverifiedWebhookMerchantRateLimit {
    const KEY: &'static str = "unverified_webhook_merchant_rate_limit";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = UNVERIFIED_WEBHOOK_PROFILE_RATE_LIMIT,
    output = u32,
    default = 0u32,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for UnverifiedWebhookProfileRateLimit {
    const KEY: &'static str = "unverified_webhook_profile_rate_limit";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = UNVERIFIED_WEBHOOK_MERCHANT_CONNECTOR_ACCOUNT_RATE_LIMIT,
    output = u32,
    default = 0u32,
    requires = dimension_state::DimensionsWithMerchantConnectorAccount,
    targeting_key = id_type::MerchantConnectorAccountId
}

impl DatabaseBackedConfig for UnverifiedWebhookMerchantConnectorAccountRateLimit {
    const KEY: &'static str = "unverified_webhook_merchant_connector_account_rate_limit";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = SAVE_WALLET_DECRYPTED_DATA,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::CustomerId
}

impl DatabaseBackedConfig for SaveWalletDecryptedData {
    const KEY: &'static str = "save_wallet_decrypted_data";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        // Matches the existing key format: "save_wallet_decrypted_data_{merchant_id}"
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SKIP_CALL_TO_CAU,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgId,
    targeting_key = id_type::OrganizationId
}

impl DatabaseBackedConfig for SkipCallToCau {
    const KEY: &'static str = "network_tokenization.skip_call_to_cau";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_organization_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = OFFER_ENGINE_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for OfferEngineEnabled {
    const KEY: &'static str = "offer_engine.enabled";
}

config! {
    superposition_key = AGENTIC_PAYMENTS_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorMerchantId,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for AgenticPaymentsEnabled {
    const KEY: &'static str = "agentic_payments_enabled";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", id.get_string_repr(), Self::KEY))
    }
}

config! {
    superposition_key = REVREC_RETRY_STATS_ENABLED,
    output = bool,
    default = true,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for RevrecRetryStatsEnabled {
    const KEY: &'static str = "revrec_retry_stats_enabled";
}

config! {
    superposition_key = OFFER_ENGINE_CREDENTIAL_SOURCE,
    output = crate::core::offer_engine::types::OfferEngineCredentialSource,
    default = crate::core::offer_engine::types::OfferEngineCredentialSource::None,
    string_enum = true,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for OfferEngineCredentialSource {
    const KEY: &'static str = "offer_engine.credential_source";
}

config! {
    superposition_key = MERCHANT_INTEGRATION_TYPE,
    output = common_enums::MerchantIntegrationType,
    default = common_enums::MerchantIntegrationType::Client,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    targeting_key = id_type::PaymentId
}

impl DatabaseBackedConfig for MerchantIntegrationType {
    const KEY: &'static str = "system.payment_integration_type";

    // Superposition gets both merchant ids; this is only the `configs`-table fallback, keyed on
    // the processor merchant like `requires_cvv` and `client_session_validation_enabled`.
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_processor_merchant_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

#[cfg(feature = "v2")]
config! {
    superposition_key = ACCOUNT_UPDATER_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::PaymentId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for AccountUpdaterEnabled {
    const KEY: &'static str = "account_updater_enabled";
}

#[cfg(feature = "v2")]
config! {
    superposition_key = ACCOUNT_UPDATER_CREDENTIAL_SOURCE,
    output = crate::core::account_updater::types::AccountUpdaterCredentialSource,
    default = crate::core::account_updater::types::AccountUpdaterCredentialSource::None,
    string_enum = true,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::PaymentId
}

#[cfg(feature = "v2")]
impl DatabaseBackedConfig for AccountUpdaterCredentialSource {
    const KEY: &'static str = "account_updater_credential_source";
}

config! {
    superposition_key = PRE_FRM_FAILURE_MODE,
    output = common_enums::PreFrmFailureMode,
    default = common_enums::PreFrmFailureMode::FailOpen,
    string_enum = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PreFrmFailureMode {
    const KEY: &'static str = "pre_frm_failure_mode";
    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = PAYOUT_FRM_CALL,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PayoutFrmCall {
    const KEY: &'static str = "payout_frm_call";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = RERUN_PAYOUT_FRM_BEFORE_AUTO_RETRY,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileIdAndConnector,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for RerunPayoutFrmBeforeAutoRetry {
    const KEY: &'static str = "rerun_payout_frm_before_auto_retry";
}

config! {
    superposition_key = CARD_ISSUER_LIST_MAX_LIMIT,
    output = i64,
    default = 18_000,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for CardIssuerListMaxLimit {
    const KEY: &'static str = "card_issuer_list_max_limit";
}

config! {
    superposition_key = USER_AUTH_V2_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for UserAuthV2Enabled {
    const KEY: &'static str = "user_auth_v2_enabled";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = PREFERRED_CONNECTORS_ROUTING_ENABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

config! {
    superposition_key = PREFERRED_CONNECTORS_ENABLED_PAYMENT_METHOD_TYPES,
    output = String,
    default = String::from("interac"),
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for PreferredConnectorsEnabledPaymentMethodTypes {
    const KEY: &'static str = "preferred_connectors_enabled_payment_method_types";
}

impl DatabaseBackedConfig for PreferredConnectorsRoutingEnabled {
    const KEY: &'static str = "preferred_connectors_routing_enabled";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        dimensions
            .get_profile_id()
            .map(|id| format!("{}_{}", Self::KEY, id.get_string_repr()))
    }
}

config! {
    superposition_key = SESSION_OVERRIDE,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileIdAndPaymentMethodType,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for SessionOverride {
    const KEY: &'static str = "session_override";

    fn db_key(dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        let profile_id = dimensions.get_profile_id()?;
        let wallet_type = dimensions.get_payment_method_type()?;
        Some(format!(
            "{}_{}_wallets_{}",
            Self::KEY,
            profile_id.get_string_repr(),
            wallet_type,
        ))
    }
}

config! {
    superposition_key = PAYOUT_BLOCKLIST_GUARD,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PayoutBlocklistGuard {
    const KEY: &'static str = "payout_blocklist_guard";
}

config! {
    superposition_key = PAYOUT_GUARD_CONFIG,
    output = hyperswitch_domain_models::card_testing_guard_data::PayoutGuardConfig,
    default = hyperswitch_domain_models::card_testing_guard_data::PayoutGuardConfig::default(),
    object = true,
    requires = dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
    targeting_key = id_type::ProfileId
}

impl DatabaseBackedConfig for PayoutGuardConfig {
    const KEY: &'static str = "payout_guard_config";
}

config! {
    superposition_key = ACCEPT_PAYMENT_AMOUNT_MISMATCH,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsWithProcessorMerchantIdAndPaymentMethodType,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for AcceptPaymentAmountMismatch {
    const KEY: &'static str = "accept_payment_amount_mismatch";
}

config! {
    superposition_key = PASSWORD_FLOW_DISABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for PasswordFlowDisabled {
    const KEY: &'static str = "password_flow_disabled";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}

config! {
    superposition_key = RECOVERY_CODES_DISABLED,
    output = bool,
    default = false,
    requires = dimension_state::DimensionsGlobal,
    targeting_key = id_type::MerchantId
}

impl DatabaseBackedConfig for RecoveryCodesDisabled {
    const KEY: &'static str = "recovery_codes_disabled";

    fn db_key(_dimensions: &impl dimension_state::DimensionsBase) -> Option<String> {
        None
    }
}
