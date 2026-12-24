use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

#[cfg(feature = "olap")]
use analytics::{opensearch::OpenSearchConfig, ReportConfig};
use api_models::enums;
use common_enums;
use common_types::{
    primitive_wrappers::SafeString,
    user::{theme::EmailThemeConfig, user_auth::MagicLinkConfigV1},
};
use common_utils::{ext_traits::ConfigExt, id_type, types::Url};
use config::{Environment, File};
use error_stack::ResultExt;
#[cfg(feature = "email")]
use external_services::email::EmailSettings;
use external_services::{
    crm::CrmManagerConfig,
    file_storage::FileStorageConfig,
    grpc_client::GrpcClientSettings,
    managers::{
        encryption_management::EncryptionManagementConfig,
        secrets_management::SecretsManagementConfig,
    },
    superposition::SuperpositionClientConfig,
};
pub use hyperswitch_interfaces::{
    configs::{
        Connectors, GlobalTenant, InternalMerchantIdProfileIdAuthSettings, InternalServicesConfig,
        Tenant, TenantUserConfig,
    },
    secrets_interface::secret_state::{
        RawSecret, SecretState, SecretStateContainer, SecuredSecret,
    },
    types::{ComparisonServiceConfig, Proxy},
};
use hyperswitch_masking::{Maskable, PeekInterface, Secret};
pub use payment_methods::configs::{
    settings::{
        BankRedirectConfig, BanksVector, ConnectorBankNames, ConnectorFields,
        CrossCurrencyMitSupportedConnectors, EligiblePaymentMethods, InstallmentConfig,
        Installments, Mandates, PaymentMethodAuth, PaymentMethodType, RequiredFieldFinal,
        RequiredFields, SupportedConnectorsForMandate, SupportedPaymentMethodTypesForMandate,
        SupportedPaymentMethodsForMandate, ZeroMandates,
    },
    AuthenticationServiceConfig, MicroServicesConfig,
};
use redis_interface::RedisSettings;
pub use router_env::config::{Log, LogConsole, LogFile, LogTelemetry};
use rust_decimal::Decimal;
use scheduler::SchedulerSettings;
use serde::Deserialize;
use storage_impl::{config::QueueStrategy, redis::cache::CacheConfig};

#[cfg(feature = "olap")]
use crate::analytics::{AnalyticsConfig, AnalyticsProvider};
#[cfg(feature = "v2")]
use crate::types::storage::revenue_recovery;
use crate::{
    configs,
    core::errors::{ApplicationError, ApplicationResult},
    env::{self, Env},
    events::EventsConfig,
    headers, logger,
    routes::app,
    AppState,
};
pub const REQUIRED_FIELDS_CONFIG_FILE: &str = "payment_required_fields_v2.toml";

#[derive(clap::Parser, Default)]
#[cfg_attr(feature = "vergen", command(version = router_env::version!()))]
pub struct CmdLineConf {
    /// Config file.
    /// Application will look for "config/config.toml" if this option isn't specified.
    #[arg(short = 'f', long, value_name = "FILE")]
    pub config_path: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Settings<S: SecretState> {
    pub server: Server,
    pub application_source: common_enums::ApplicationSource,
    pub proxy: Proxy,
    pub env: Env,
    pub sage: SecretStateContainer<SageSettings, S>,
    pub master_database: SecretStateContainer<Database, S>,
    /// Falls back to `master_database` when not configured.
    pub accounts_database: Option<SecretStateContainer<Database, S>>,
    /// Falls back to `master_database` when not configured.
    pub global_database: Option<SecretStateContainer<Database, S>>,
    #[cfg(feature = "olap")]
    pub replica_database: SecretStateContainer<Database, S>,
    pub redis: RedisSettings,
    /// Per-cache tuning for the in-memory caches. Anything left unset keeps the compiled-in
    /// default for that cache.
    pub cache: CacheConfig,
    pub log: Log,
    #[cfg(feature = "deja")]
    #[serde(default)]
    pub deja: DejaSettings,
    pub secrets: SecretStateContainer<Secrets, S>,
    pub fallback_merchant_ids_api_key_auth: Option<FallbackMerchantIds>,
    pub locker: Locker,
    pub key_manager: SecretStateContainer<KeyManagerConfig, S>,
    pub connectors: Connectors,
    pub forex_api: SecretStateContainer<ForexApi, S>,
    pub refund: Refund,
    pub eph_key: ClientSecretConfig,
    pub scheduler: Option<SchedulerSettings>,
    #[cfg(feature = "kv_store")]
    pub drainer: DrainerSettings,
    pub jwekey: SecretStateContainer<Jwekey, S>,
    pub webhooks: WebhooksSettings,
    pub incoming_webhooks: IncomingWebhooksSettings,
    #[serde(default)]
    pub webhook_token: WebhookTokenSettings,
    pub pm_filters: ConnectorFilters,
    pub customer_acceptance_support: CustomerAcceptanceSupportConfig,
    pub bank_config: BankRedirectConfig,
    pub api_keys: SecretStateContainer<ApiKeys, S>,
    pub file_storage: FileStorageConfig,
    pub encryption_management: EncryptionManagementConfig,
    pub secrets_management: SecretsManagementConfig,
    pub tokenization: TokenizationConfig,
    pub connector_customer: ConnectorCustomer,
    #[cfg(feature = "dummy_connector")]
    pub dummy_connector: DummyConnector,
    #[cfg(feature = "email")]
    pub email: EmailSettings,
    pub user: UserSettings,
    pub oidc: SecretStateContainer<OidcSettings, S>,
    pub crm: CrmManagerConfig,
    pub cors: CorsSettings,
    pub mandates: Mandates,
    pub zero_mandates: ZeroMandates,
    pub installments: Installments,
    pub installment_config: InstallmentConfig,
    pub network_transaction_id_supported_connectors: NetworkTransactionIdSupportedConnectors,
    pub card_only_mit_supported_connectors: CardOnlyMitSupportedConnectors,
    pub notify_iframe_exit_and_redirect: NotifyIframeExitAndRedirectConnectors,
    pub list_dispute_supported_connectors: ListDiputeSupportedConnectors,
    pub required_fields: RequiredFields,
    pub delayed_session_response: DelayedSessionConfig,
    pub webhook_source_verification_call: WebhookSourceVerificationCall,
    pub billing_connectors_payment_sync: BillingConnectorPaymentsSyncCall,
    pub billing_connectors_invoice_sync: BillingConnectorInvoiceSyncCall,
    pub billing_connectors_invoice_record_back: BillingConnectorInvoiceRecordBackCall,
    pub billing_connectors_dispute_record_back: BillingConnectorDisputeRecordBackCall,
    pub payment_method_auth: SecretStateContainer<PaymentMethodAuth, S>,
    pub connector_request_reference_id_config: ConnectorRequestReferenceIdConfig,
    #[cfg(feature = "payouts")]
    pub payouts: Payouts,
    pub payout_method_filters: ConnectorFilters,
    pub l2_l3_data_config: L2L3DataConfig,
    pub debit_routing_config: DebitRoutingConfig,
    pub applepay_decrypt_keys: SecretStateContainer<ApplePayDecryptConfig, S>,
    pub paze_decrypt_keys: Option<SecretStateContainer<PazeDecryptConfig, S>>,
    pub google_pay_decrypt_keys: Option<SecretStateContainer<GooglePayDecryptConfig, S>>,
    pub multiple_api_version_supported_connectors: MultipleApiVersionSupportedConnectors,
    pub applepay_merchant_configs: SecretStateContainer<ApplepayMerchantConfigs, S>,
    pub lock_settings: LockSettings,
    pub temp_locker_enable_config: TempLockerEnableConfig,
    pub generic_link: GenericLink,
    pub payment_link: PaymentLink,
    #[cfg(feature = "olap")]
    pub analytics: SecretStateContainer<AnalyticsConfig, S>,
    #[cfg(feature = "kv_store")]
    pub kv_config: KvConfig,
    #[cfg(feature = "frm")]
    pub frm: Frm,
    #[cfg(feature = "olap")]
    pub report_download_config: ReportConfig,
    #[cfg(feature = "olap")]
    pub opensearch: OpenSearchConfig,
    pub events: EventsConfig,
    #[cfg(feature = "olap")]
    pub connector_onboarding: SecretStateContainer<ConnectorOnboarding, S>,
    pub unmasked_headers: UnmaskedHeaders,
    pub multitenancy: Multitenancy,
    pub saved_payment_methods: EligiblePaymentMethods,
    pub user_auth_methods: SecretStateContainer<UserAuthMethodSettings, S>,
    pub decision: Option<DecisionConfig>,
    pub locker_based_open_banking_connectors: LockerBasedRecipientConnectorList,
    pub grpc_client: GrpcClientSettings,
    pub cell_information: CellInformation,
    pub network_tokenization_supported_card_networks: NetworkTokenizationSupportedCardNetworks,
    pub alt_id_required_card_networks_and_connector: AltIdRequiredCardNetworksAndConnector,
    pub network_tokenization_service: Option<SecretStateContainer<NetworkTokenizationService, S>>,
    pub network_tokenization_supported_connectors: NetworkTokenizationSupportedConnectors,
    pub theme: ThemeSettings,
    pub platform: Platform,
    pub authentication_providers: AuthenticationProviders,
    pub open_router: OpenRouter,
    #[cfg(feature = "v2")]
    pub revenue_recovery: revenue_recovery::RevenueRecoverySettings,
    pub merchant_advice_codes: MerchantAdviceCodeLookupConfig,
    pub clone_connector_allowlist: Option<CloneConnectorAllowlistConfig>,
    pub merchant_id_auth: MerchantIdAuthSettings,
    pub internal_merchant_id_profile_id_auth: InternalMerchantIdProfileIdAuthSettings,
    #[serde(default)]
    pub infra_values: Option<HashMap<String, String>>,
    #[serde(default)]
    pub enhancement: Option<HashMap<String, String>>,
    pub superposition: SecretStateContainer<SuperpositionClientConfig, S>,
    pub offer_engine: Option<SecretStateContainer<OfferEngineConfig, S>>,
    pub proxy_status_mapping: ProxyStatusMapping,
    #[serde(default)]
    pub health_check: HealthCheckConfig,
    pub trace_header: TraceHeaderConfig,
    pub internal_services: InternalServicesConfig,
    #[serde(default)]
    pub micro_services: MicroServicesConfig,
    pub comparison_service: Option<ComparisonServiceConfig>,
    pub authentication_service_enabled_connectors: AuthenticationServiceEnabledConnectors,
    pub save_payment_method_on_session: OnSessionConfig,
    pub account_updater: Option<SecretStateContainer<AccountUpdaterConfig, S>>,
    pub agentic_payments: Option<AgenticPaymentsConfig>,
    #[serde(default)]
    pub untrusted_input: UntrustedInputSettings,
}

#[derive(Debug, Deserialize, Clone)]
pub struct AgenticPaymentsConfig {
    pub base_url: url::Url,
}

/// How free-form input, such as metadata, is checked.
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct UntrustedInputSettings {
    /// What happens to input in a request. Stored values and values from connectors are only
    /// counted and logged, so they have no settings yet.
    pub request: UntrustedRequestSettings,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct UntrustedRequestSettings {
    /// Rules that refuse the request. Breaking any other rule is only counted and logged.
    #[serde(deserialize_with = "deserialize_optional_hashset")]
    pub enforced_rules: Option<HashSet<untrusted_input::Rule>>,
}

#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum DejaMode {
    #[default]
    Disabled,
    Record,
    Replay,
}

#[cfg(feature = "deja")]
impl DejaMode {
    pub fn is_disabled(&self) -> bool {
        matches!(self, Self::Disabled)
    }

    pub fn is_record(&self) -> bool {
        matches!(self, Self::Record)
    }

    pub fn is_replay(&self) -> bool {
        matches!(self, Self::Replay)
    }
}

#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct DejaSettings {
    pub mode: DejaMode,
    pub run_id: Option<String>,
    pub recording: DejaRecordingSettings,
    pub replay: DejaReplaySettings,
    pub sampler: DejaSamplerSettings,
    pub identity: DejaIdentitySettings,
    pub writer: DejaWriterSettings,
}

#[cfg(feature = "deja")]
impl DejaSettings {
    pub fn effective_run_id(&self) -> Option<&str> {
        self.run_id.as_deref().filter(|run_id| !run_id.is_empty())
    }
}

#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct DejaRecordingSettings {
    // Execution-graph capture is coupled to the runtime mode (the graph layer
    // rides the installed Record/Replay hook), so there is no `graph` dial here.
    pub kafka: DejaRecordingKafkaSettings,
}

#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct DejaRecordingKafkaSettings {
    pub topic: Option<String>,
    pub brokers: Vec<String>,
    pub client_id: Option<String>,
    pub acks: String,
    pub idempotence: bool,
    pub compression: Option<String>,
    pub linger: Option<u64>,
    pub message_timeout: Option<u64>,
    /// rdkafka producer send-buffer depth — the loss-budget knob. A full buffer
    /// surfaces as enqueue errors the writer accounts as dropped (never memory
    /// growth); tune per environment. Default matches the former hardcoded cap.
    pub queue_buffering_max_messages: usize,
}

#[cfg(feature = "deja")]
impl DejaRecordingKafkaSettings {
    pub fn effective_topic(&self) -> Option<&str> {
        self.topic.as_deref().filter(|topic| !topic.is_empty())
    }
}

#[cfg(feature = "deja")]
impl Default for DejaRecordingKafkaSettings {
    fn default() -> Self {
        Self {
            topic: None,
            brokers: Vec::new(),
            client_id: None,
            acks: "all".to_owned(),
            idempotence: true,
            compression: None,
            linger: None,
            message_timeout: Some(30_000),
            queue_buffering_max_messages: 100_000,
        }
    }
}

#[cfg(feature = "deja")]
#[derive(Debug, Default, Deserialize, Clone)]
#[serde(default)]
pub struct DejaReplaySettings {
    pub source: Option<String>,
    pub lookup_dir: Option<PathBuf>,
    pub observed_sink: Option<String>,
}

/// Per-request recording-sampler settings. The sampler is active exactly when
/// `deja.mode = "record"` — there is no separate on/off switch; `fail_closed`
/// governs what happens when the sampling source cannot answer.
#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct DejaSamplerSettings {
    pub record_key: Option<String>,
    pub timeout_ms: u64,
    pub fail_closed: bool,
}

#[cfg(feature = "deja")]
impl Default for DejaSamplerSettings {
    fn default() -> Self {
        Self {
            record_key: None,
            timeout_ms: 25,
            fail_closed: true,
        }
    }
}

#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct DejaIdentitySettings {
    pub pod_name_env: String,
    pub git_sha_env: String,
    pub instance_id: Option<String>,
    pub code_sha: Option<String>,
}

#[cfg(feature = "deja")]
impl Default for DejaIdentitySettings {
    fn default() -> Self {
        Self {
            pod_name_env: "POD_NAME".to_owned(),
            git_sha_env: "VERGEN_GIT_SHA".to_owned(),
            instance_id: None,
            code_sha: None,
        }
    }
}

#[cfg(feature = "deja")]
#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct DejaWriterSettings {
    pub queue_capacity: usize,
    pub batch_size: usize,
    pub flush_after_records: usize,
    pub flush_interval_ms: u64,
    pub shutdown_flush_ms: u64,
}

#[cfg(feature = "deja")]
impl Default for DejaWriterSettings {
    fn default() -> Self {
        Self {
            queue_capacity: 8_192,
            batch_size: 500,
            flush_after_records: 500,
            flush_interval_ms: 1_000,
            shutdown_flush_ms: 5_000,
        }
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct OnSessionConfig {
    #[serde(default, deserialize_with = "deserialize_hashmap")]
    pub unsupported_payment_methods:
        HashMap<enums::PaymentMethod, HashSet<enums::PaymentMethodType>>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum AccountUpdaterConfig {
    Juspay(JuspayAccountUpdaterConfig),
}

#[derive(Debug, Deserialize, Clone)]
pub struct JuspayAccountUpdaterConfig {
    pub base_url: url::Url,
    pub api_key: Secret<String>,
    pub merchant_id: String,
    pub euler_encryption_public_key: Secret<String>,
    pub au_decryption_pvt_key: Secret<String>,
    pub card_sync_key_id: String,
    #[serde(deserialize_with = "deserialize_hashset")]
    pub supported_card_networks: HashSet<enums::CardNetwork>,
    #[serde(default = "default_account_updater_refresh_timeout_in_secs")]
    pub refresh_timeout_in_secs: u64,
}

fn default_account_updater_refresh_timeout_in_secs() -> u64 {
    5
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DebitRoutingConfig {
    #[serde(deserialize_with = "deserialize_hashmap")]
    pub connector_supported_debit_networks: HashMap<enums::Connector, HashSet<enums::CardNetwork>>,
    #[serde(deserialize_with = "deserialize_hashset")]
    pub supported_currencies: HashSet<enums::Currency>,
    #[serde(deserialize_with = "deserialize_hashset")]
    pub supported_connectors: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct OpenRouter {
    pub dynamic_routing_enabled: bool,
    pub static_routing_enabled: bool,
    pub url: String,
    /// Browser-facing Decision Engine dashboard base URL, used for the merchant SSO redirect.
    #[serde(default)]
    pub dashboard_url: String,
    /// Shared secret sent as the `x-admin-secret` header on Decision Engine requests. The DE
    /// verifies it on admin endpoints (merchant provisioning, SSO code mint) and accepts it as
    /// service-to-service auth on its protected routes. Decrypted via secrets management when
    /// enabled; empty disables the header.
    #[serde(default)]
    pub admin_secret: Secret<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct CloneConnectorAllowlistConfig {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_names: HashSet<enums::Connector>,
    #[serde(deserialize_with = "deserialize_hashmap")]
    pub payment_method_types: HashMap<enums::PaymentMethod, HashSet<enums::PaymentMethodType>>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct Platform {
    pub enabled: bool,
    pub allow_connected_merchants: bool,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct SageSettings {
    pub enabled: bool,
    pub base_url: String,
    pub mint_path: String,
    pub infra_key: Secret<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Multitenancy {
    pub tenants: TenantConfig,
    pub enabled: bool,
    pub global_tenant: GlobalTenant,
}

impl Multitenancy {
    pub fn get_tenants(&self) -> &HashMap<id_type::TenantId, Tenant> {
        &self.tenants.0
    }
    pub fn get_tenant_ids(&self) -> Vec<id_type::TenantId> {
        self.tenants
            .0
            .values()
            .map(|tenant| tenant.tenant_id.clone())
            .collect()
    }
    pub fn get_tenant(&self, tenant_id: &id_type::TenantId) -> Option<&Tenant> {
        self.tenants.0.get(tenant_id)
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DecisionConfig {
    pub base_url: String,
}

type StorageInterfaceMap = HashMap<id_type::TenantId, Box<dyn app::StorageInterface>>;
type AccountsStorageInterfaceMap =
    HashMap<id_type::TenantId, Box<dyn app::AccountsStorageInterface>>;

#[derive(Debug, Clone, Default)]
pub struct TenantConfig(pub HashMap<id_type::TenantId, Tenant>);

impl TenantConfig {
    /// # Panics
    ///
    /// Panics if Failed to create event handler
    pub async fn get_store_interface_maps(
        &self,
        storage_impl: &app::StorageImpl,
        conf: &configs::Settings,
        cache_store: Arc<storage_impl::redis::RedisStore>,
        caches: Arc<storage_impl::redis::cache::Caches>,
        testable: bool,
    ) -> (StorageInterfaceMap, AccountsStorageInterfaceMap) {
        #[allow(clippy::expect_used)]
        let event_handler = conf
            .events
            .get_event_handler()
            .await
            .expect("Failed to create event handler");
        let tenant_stores =
            futures::future::join_all(self.0.iter().map(|(tenant_name, tenant)| async {
                let store = Box::pin(AppState::get_store_interface(
                    storage_impl,
                    &event_handler,
                    conf,
                    tenant,
                    conf.master_database.clone().into_inner(),
                    conf.accounts_database_config(),
                    cache_store.clone(),
                    caches.clone(),
                    testable,
                ))
                .await;
                (tenant_name.clone(), store)
            }))
            .await;

        let stores = tenant_stores
            .iter()
            .map(|(tenant_name, store)| (tenant_name.clone(), store.get_storage_interface()))
            .collect();
        let accounts_store = tenant_stores
            .iter()
            .map(|(tenant_name, store)| {
                (tenant_name.clone(), store.get_accounts_storage_interface())
            })
            .collect();
        (stores, accounts_store)
    }
    #[cfg(feature = "olap")]
    pub async fn get_pools_map(
        &self,
        analytics_config: &AnalyticsConfig,
    ) -> HashMap<id_type::TenantId, AnalyticsProvider> {
        futures::future::join_all(self.0.iter().map(|(tenant_name, tenant)| async {
            (
                tenant_name.clone(),
                AnalyticsProvider::from_conf(analytics_config, tenant).await,
            )
        }))
        .await
        .into_iter()
        .collect()
    }
}
#[derive(Debug, Deserialize, Clone, Default)]
pub struct L2L3DataConfig {
    pub enabled: bool,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct UnmaskedHeaders {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub keys: HashSet<String>,
}

#[cfg(feature = "frm")]
#[derive(Debug, Deserialize, Clone, Default)]
pub struct Frm {
    pub enabled: bool,
}

#[derive(Debug, Deserialize, Clone)]
pub struct KvConfig {
    pub ttl: u32,
    pub soft_kill: Option<bool>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct KeyManagerConfig {
    pub enabled: bool,
    pub url: String,
    #[cfg(feature = "keymanager_mtls")]
    pub cert: Secret<String>,
    #[cfg(feature = "keymanager_mtls")]
    pub ca: Secret<String>,
    #[serde(default = "default_key_store_decryption_behavior")]
    pub use_legacy_key_store_decryption: bool,
}

fn default_key_store_decryption_behavior() -> bool {
    true
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct GenericLink {
    pub payment_method_collect: GenericLinkEnvConfig,
    pub payout_link: GenericLinkEnvConfig,
}

#[derive(Debug, Deserialize, Clone)]
pub struct GenericLinkEnvConfig {
    pub sdk_url: url::Url,
    pub expiry: u32,
    pub ui_config: GenericLinkEnvUiConfig,
    #[serde(deserialize_with = "deserialize_hashmap")]
    pub enabled_payment_methods: HashMap<enums::PaymentMethod, HashSet<enums::PaymentMethodType>>,
}

impl Default for GenericLinkEnvConfig {
    fn default() -> Self {
        Self {
            #[allow(clippy::expect_used)]
            sdk_url: url::Url::parse("http://localhost:9050/HyperLoader.js")
                .expect("Failed to parse default SDK URL"),
            expiry: 900,
            ui_config: GenericLinkEnvUiConfig::default(),
            enabled_payment_methods: HashMap::default(),
        }
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct GenericLinkEnvUiConfig {
    pub logo: url::Url,
    pub merchant_name: Secret<String>,
    pub theme: String,
}

#[allow(clippy::panic)]
impl Default for GenericLinkEnvUiConfig {
    fn default() -> Self {
        Self {
            #[allow(clippy::expect_used)]
            logo: url::Url::parse("https://hyperswitch.io/favicon.ico")
                .expect("Failed to parse default logo URL"),
            merchant_name: Secret::new("HyperSwitch".to_string()),
            theme: "#4285F4".to_string(),
        }
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct PaymentLink {
    pub sdk_url: url::Url,
}

impl Default for PaymentLink {
    fn default() -> Self {
        Self {
            #[allow(clippy::expect_used)]
            sdk_url: url::Url::parse("https://beta.hyperswitch.io/v0/HyperLoader.js")
                .expect("Failed to parse default SDK URL"),
        }
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct ForexApi {
    pub api_key: Secret<String>,
    pub fallback_api_key: Secret<String>,
    pub data_expiration_delay_in_seconds: u32,
    pub redis_lock_timeout_in_seconds: u32,
    pub redis_ttl_in_seconds: u32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct OfferEngineConfig {
    pub base_url: url::Url,
    pub api_key: Option<Secret<String>>,
    pub merchant_id: Option<String>,
}

impl OfferEngineConfig {
    pub fn validate(&self) -> ApplicationResult<()> {
        common_utils::fp_utils::when(!self.base_url.path().ends_with('/'), || {
            Err(ApplicationError::InvalidConfigurationValueError(
                "offer_engine.base_url must end with a trailing slash".into(),
            ))
        })?;
        common_utils::fp_utils::when(
            self.api_key
                .as_ref()
                .is_some_and(|api_key| api_key.peek().is_empty()),
            || {
                Err(ApplicationError::InvalidConfigurationValueError(
                    "offer_engine.api_key must not be empty".into(),
                ))
            },
        )?;
        common_utils::fp_utils::when(
            self.merchant_id
                .as_ref()
                .is_some_and(|merchant_id| merchant_id.is_empty()),
            || {
                Err(error_stack::Report::from(
                    ApplicationError::InvalidConfigurationValueError(
                        "offer_engine.merchant_id must not be empty".into(),
                    ),
                ))
            },
        )
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DefaultExchangeRates {
    pub base_currency: String,
    pub conversion: HashMap<String, Conversion>,
    pub timestamp: i64,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct Conversion {
    #[serde(with = "rust_decimal::serde::str")]
    pub to_factor: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub from_factor: Decimal,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct ApplepayMerchantConfigs {
    pub merchant_cert: Secret<String>,
    pub merchant_cert_key: Secret<String>,
    pub common_merchant_identifier: Secret<String>,
    pub applepay_endpoint: String,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct MultipleApiVersionSupportedConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub supported_connectors: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(transparent)]
pub struct TokenizationConfig(pub HashMap<String, PaymentMethodTokenFilter>);

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(transparent)]
pub struct TempLockerEnableConfig(pub HashMap<String, TempLockerEnablePaymentMethodFilter>);

#[derive(Debug, Deserialize, Clone, Default)]
pub struct ConnectorCustomer {
    #[cfg(feature = "payouts")]
    #[serde(deserialize_with = "deserialize_hashset")]
    pub payout_connector_list: HashSet<enums::PayoutConnectors>,
}

#[cfg(feature = "dummy_connector")]
#[derive(Debug, Deserialize, Clone, Default)]
pub struct DummyConnector {
    pub enabled: bool,
    pub payment_ttl: i64,
    pub payment_duration: u64,
    pub payment_tolerance: u64,
    pub payment_retrieve_duration: u64,
    pub payment_retrieve_tolerance: u64,
    pub payment_complete_duration: i64,
    pub payment_complete_tolerance: i64,
    pub refund_ttl: i64,
    pub refund_duration: u64,
    pub refund_tolerance: u64,
    pub refund_retrieve_duration: u64,
    pub refund_retrieve_tolerance: u64,
    pub authorize_ttl: i64,
    pub assets_base_url: String,
    pub default_return_url: String,
    pub slack_invite_url: String,
    pub discord_invite_url: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct CorsSettings {
    #[serde(default, deserialize_with = "deserialize_hashset")]
    pub origins: HashSet<String>,
    #[serde(default)]
    pub wildcard_origin: bool,
    pub max_age: usize,
    #[serde(deserialize_with = "deserialize_hashset")]
    pub allowed_methods: HashSet<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct AuthenticationProviders {
    #[serde(deserialize_with = "deserialize_connector_list")]
    pub click_to_pay: HashSet<enums::Connector>,
}

fn deserialize_connector_list<'a, D>(deserializer: D) -> Result<HashSet<enums::Connector>, D::Error>
where
    D: serde::Deserializer<'a>,
{
    use serde::de::Error;

    #[derive(Deserialize)]
    struct Wrapper {
        connector_list: String,
    }

    let wrapper = Wrapper::deserialize(deserializer)?;
    wrapper
        .connector_list
        .split(',')
        .map(|s| s.trim().parse().map_err(D::Error::custom))
        .collect()
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct AuthenticationServiceEnabledConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct NetworkTransactionIdSupportedConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<enums::Connector>,
    /// Connectors that take a saved decrypted Apple Pay or Google Pay token with the network
    /// transaction id for a merchant initiated payment. Empty when not configured.
    #[serde(default, deserialize_with = "deserialize_hashset")]
    pub wallet_connector_list: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct CardOnlyMitSupportedConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct NotifyIframeExitAndRedirectConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<enums::Connector>,
}

/// Connectors that support only dispute list API for syncing disputes with Hyperswitch
#[derive(Debug, Deserialize, Clone, Default)]
pub struct ListDiputeSupportedConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct NetworkTokenizationSupportedCardNetworks {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub card_networks: HashSet<enums::CardNetwork>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct AltIdRequiredCardNetworksAndConnector {
    pub networks: HashMap<enums::CardNetwork, HashSet<enums::Connector>>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct NetworkTokenizationService {
    pub generate_token_url: url::Url,
    pub fetch_token_url: url::Url,
    pub check_tokenize_eligibility_url: url::Url,
    pub token_service_api_key: Secret<String>,
    pub public_key: Secret<String>,
    pub private_key: Secret<String>,
    pub key_id: String,
    pub delete_token_url: url::Url,
    pub check_token_status_url: url::Url,
    pub webhook_source_verification_key: Secret<String>,
    pub fetch_altid_url: url::Url,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct PaymentMethodTokenFilter {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub payment_method: HashSet<diesel_models::enums::PaymentMethod>,
    pub allowed_card_authentication_type: Option<common_enums::AuthenticationType>,
    pub payment_method_type: Option<PaymentMethodTypeTokenFilter>,
    pub long_lived_token: bool,
    pub apple_pay_pre_decrypt_flow: Option<ApplePayPreDecryptFlow>,
    pub google_pay_pre_decrypt_flow: Option<GooglePayPreDecryptFlow>,
    pub flow: Option<PaymentFlow>,
}

#[derive(Debug, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum PaymentFlow {
    Mandates,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum ApplePayPreDecryptFlow {
    #[default]
    ConnectorTokenization,
    NetworkTokenization,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum GooglePayPreDecryptFlow {
    #[default]
    ConnectorTokenization,
    NetworkTokenization,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct TempLockerEnablePaymentMethodFilter {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub payment_method: HashSet<diesel_models::enums::PaymentMethod>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(
    deny_unknown_fields,
    tag = "type",
    content = "list",
    rename_all = "snake_case"
)]
pub enum PaymentMethodTypeTokenFilter {
    #[serde(deserialize_with = "deserialize_hashset")]
    EnableOnly(HashSet<diesel_models::enums::PaymentMethodType>),
    #[serde(deserialize_with = "deserialize_hashset")]
    DisableOnly(HashSet<diesel_models::enums::PaymentMethodType>),
    #[default]
    AllAccepted,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(transparent)]
pub struct ConnectorFilters(pub HashMap<String, PaymentMethodFilters>);

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(transparent)]
pub struct PaymentMethodFilters(pub HashMap<PaymentMethodFilterKey, CurrencyCountryFlowFilter>);

#[derive(Debug, Deserialize, Clone, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum PaymentMethodFilterKey {
    PaymentMethodType(enums::PaymentMethodType),
    CardNetwork(enums::CardNetwork),
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(transparent)]
pub struct CustomerAcceptanceSupportConfig(
    pub HashMap<enums::PaymentMethod, PaymentMethodTypeCustomerAcceptanceSupport>,
);

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(transparent)]
pub struct PaymentMethodTypeCustomerAcceptanceSupport(
    pub HashMap<enums::PaymentMethodType, common_enums::CustomerAcceptanceSupport>,
);

impl CustomerAcceptanceSupportConfig {
    pub fn get_customer_acceptance_support(
        &self,
        payment_method: enums::PaymentMethod,
        payment_method_type: enums::PaymentMethodType,
    ) -> common_enums::CustomerAcceptanceSupport {
        self.0
            .get(&payment_method)
            .and_then(|pm_types| pm_types.0.get(&payment_method_type))
            .copied()
            .unwrap_or_default()
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct CurrencyCountryFlowFilter {
    #[serde(deserialize_with = "deserialize_optional_hashset")]
    pub currency: Option<HashSet<enums::Currency>>,
    #[serde(deserialize_with = "deserialize_optional_hashset")]
    pub country: Option<HashSet<enums::CountryAlpha2>>,
    pub not_available_flows: Option<NotAvailableFlows>,
}

#[derive(Debug, Deserialize, Copy, Clone, Default)]
#[serde(default)]
pub struct NotAvailableFlows {
    pub capture_method: Option<enums::CaptureMethod>,
}

#[cfg(feature = "payouts")]
#[derive(Debug, Deserialize, Clone)]
#[cfg_attr(feature = "v2", derive(Default))] // Configs are read from the config file in config/payout_required_fields.toml
pub struct PayoutRequiredFields(pub HashMap<enums::PaymentMethod, PaymentMethodType>);

#[derive(Debug, Default, Deserialize, Clone)]
#[serde(default)]
pub struct Secrets {
    pub jwt_secret: Secret<String>,
    pub admin_api_key: Secret<String>,
    pub master_enc_key: Secret<String>,
}

#[derive(Debug, Default, Deserialize, Clone)]
#[serde(default)]
pub struct FallbackMerchantIds {
    #[serde(deserialize_with = "deserialize_merchant_ids")]
    pub merchant_ids: HashSet<id_type::MerchantId>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UserSettings {
    pub password_validity_in_days: u16,
    pub two_factor_auth_expiry_in_secs: i64,
    pub totp_issuer_name: String,
    pub base_url: String,
    pub force_two_factor_auth: bool,
    pub force_cookies: bool,
    pub idle_session_timeout_in_secs: Option<u32>,
    #[serde(default)]
    pub accept_password_on_signup_with_merchant_id: bool,
    pub internal_merchant_id: id_type::MerchantId,
    pub email_token_expiry_in_secs: u64,
    pub password_max_attempts: u16,
    pub password_lock_duration_in_secs: i64,
    pub forgot_password_max_attempts: u16,
    pub forgot_password_attempts_window_in_secs: i64,
    pub signup_disabled: bool,
    pub signup_contact_email: String,
    pub default_magic_link_config: MagicLinkConfigV1,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OidcSettings {
    pub key: HashMap<String, OidcKey>,
    pub client: HashMap<String, OidcClient>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OidcKey {
    pub kid: String,
    pub private_key: Secret<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OidcClient {
    pub client_id: String,
    pub client_secret: Secret<String>,
    pub redirect_uri: String,
}

impl OidcSettings {
    pub fn get_client(&self, client_id: &str) -> Option<&OidcClient> {
        self.client.values().find(|c| c.client_id == client_id)
    }

    // deja: split out of get_signing_key so the sort's property — candidate
    // order follows the key set's content, not which `HashMap` instance holds
    // it — is testable without pinning the draw. See the tests below.
    fn sorted_key_ids(&self) -> Vec<&String> {
        // `HashMap` iteration is seeded per process, so seaming the draw alone
        // is not enough — a recorded index would select a different key on
        // replay. Sorting gives the index a stable meaning.
        let mut key_ids: Vec<&String> = self.key.keys().collect();
        key_ids.sort_unstable();
        key_ids
    }

    pub fn get_signing_key(&self) -> Option<&OidcKey> {
        let key_ids = self.sorted_key_ids();

        let index = common_utils::generate_random_index(key_ids.len())?;
        self.key.get(key_ids.get(index).copied()?)
    }

    pub fn get_all_keys(&self) -> Vec<&OidcKey> {
        self.key.values().collect()
    }
}

#[cfg(test)]
mod oidc_signing_key_tests {
    use std::collections::HashMap;

    use hyperswitch_masking::Secret;

    use super::{OidcClient, OidcKey, OidcSettings};

    fn oidc_key(kid: &str) -> OidcKey {
        OidcKey {
            kid: kid.to_string(),
            private_key: Secret::new(String::new()),
        }
    }

    fn oidc_settings_with_keys(kids: &[&str]) -> OidcSettings {
        OidcSettings {
            key: kids
                .iter()
                .map(|kid| (kid.to_string(), oidc_key(kid)))
                .collect::<HashMap<String, OidcKey>>(),
            client: HashMap::<String, OidcClient>::new(),
        }
    }

    // deja: a replay reproduces `self.key`'s content from config, not its
    // iteration order -- `HashMap`'s hasher is seeded per instance, so two
    // `OidcSettings` built from the same config data can iterate their keys
    // in a different order. `get_signing_key` sorts before drawing so the
    // recorded index still names the same key; that is the property this
    // test asserts, and it is not visible from either single call's result
    // shape alone. If the sort in `sorted_key_ids` is ever dropped, two
    // independently-constructed instances holding the same key set resolve
    // their candidate order from raw hasher-seeded iteration, which very
    // reliably differs across instances for a set this size -- so this
    // assertion fails on that regression rather than passing by accident.
    #[test]
    fn signing_key_order_is_independent_of_which_hashmap_instance_holds_it() {
        let kids = ["a", "m", "z", "b", "y", "c", "x", "d", "w", "e"];

        let first = oidc_settings_with_keys(&kids);
        let second = oidc_settings_with_keys(&kids);

        assert_eq!(
            first.sorted_key_ids(),
            second.sorted_key_ids(),
            "the same signing-key set, built as two separate HashMap instances, \
             produced a different candidate order -- a recorded index would no \
             longer name the same key on replay"
        );
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Locker {
    pub host: String,
    pub mock_locker: bool,
    pub locker_signing_key_id: String,
    pub locker_enabled: bool,
    pub ttl_for_storage_in_secs: i64,
    pub decryption_scheme: DecryptionScheme,
    pub create_entity_on_merchant_create: bool,
    #[cfg(feature = "v2")]
    pub jws_fingerprint_response: bool,
    #[cfg(feature = "v2")]
    pub use_batched_fingerprint: bool,
}

impl Locker {
    pub fn get_host(&self, endpoint_path: &str) -> String {
        let mut url = self.host.clone();
        url.push_str(endpoint_path);
        url
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub enum DecryptionScheme {
    #[default]
    #[serde(rename = "RSA-OAEP")]
    RsaOaep,
    #[serde(rename = "RSA-OAEP-256")]
    RsaOaep256,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Refund {
    pub max_attempts: usize,
    pub max_age: i64,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct ClientSecretConfig {
    pub validity: i64,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Jwekey {
    pub vault_encryption_key: Secret<String>,
    pub vault_private_key: Secret<String>,
    pub tunnel_private_key: Secret<String>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Server {
    pub port: u16,
    pub workers: usize,
    pub host: String,
    pub request_body_limit: usize,
    pub shutdown_timeout: u64,
    pub keep_alive: u64,
    pub client_request_timeout: u64,
    pub client_disconnect_timeout: u64,
    /// Header carrying the client IP of incoming requests. The edge proxy must set it, overwriting
    /// any value sent by the client. Read it through [`Settings::source_ip_header`].
    pub source_ip_header: Option<String>,
    #[cfg(feature = "tls")]
    pub tls: Option<ServerTls>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Database {
    pub username: String,
    pub password: Secret<String>,
    pub host: String,
    pub port: u16,
    pub dbname: String,
    #[serde(alias = "pool_size")]
    pub max_pool_size: u32,
    pub connection_timeout: u64,
    pub queue_strategy: QueueStrategy,
    #[serde(alias = "min_idle")]
    pub min_idle_pool_size: u32,
    pub max_lifetime: u64,
    pub idle_timeout: u64,
    pub keepalives_idle: u64,
    pub keepalives_interval: u64,
    pub keepalives_count: u32,
    pub tcp_user_timeout_ms: u64,
}

impl From<Database> for storage_impl::config::Database {
    fn from(val: Database) -> Self {
        Self {
            username: val.username,
            password: val.password,
            host: val.host,
            port: val.port,
            dbname: val.dbname,
            max_pool_size: val.max_pool_size,
            connection_timeout: val.connection_timeout,
            queue_strategy: val.queue_strategy,
            min_idle_pool_size: val.min_idle_pool_size,
            max_lifetime: val.max_lifetime,
            idle_timeout: val.idle_timeout,
            keepalives_idle: val.keepalives_idle,
            keepalives_interval: val.keepalives_interval,
            keepalives_count: val.keepalives_count,
            tcp_user_timeout_ms: val.tcp_user_timeout_ms,
        }
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct SupportedConnectors {
    pub wallets: Vec<String>,
}

#[cfg(feature = "kv_store")]
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DrainerSettings {
    pub stream_name: String,
    pub num_partitions: u8,
    pub max_read_count: u64,
    pub shutdown_interval: u32, // in milliseconds
    pub loop_interval: u32,     // in milliseconds
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MerchantIdAuthSettings {
    pub merchant_id_auth_enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct HealthCheckConfig {
    /// External URL called by the deep health check to verify outgoing connectivity
    pub outgoing_call_url: String,
}

impl Default for HealthCheckConfig {
    fn default() -> Self {
        Self {
            outgoing_call_url: "https://api.stripe.com/healthcheck".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProxyStatusMapping {
    pub proxy_connector_http_status_code: bool,
}

impl ProxyStatusMapping {
    pub fn extract_connector_http_status_code(
        &self,
        response_headers: &[(String, Maskable<String>)],
    ) -> Option<actix_web::http::StatusCode> {
        self.proxy_connector_http_status_code
            .then_some(response_headers)
            .and_then(|headers| {
                headers
                    .iter()
                    .find(|(key, _)| key.as_str() == headers::X_CONNECTOR_HTTP_STATUS_CODE)
            })
            .and_then(|(_, value)| {
                value
                    .clone()
                    .into_inner()
                    .parse::<u16>()
                    .map_err(|err| {
                        logger::error!(
                            "Failed to parse connector_http_status_code from header: {:?}",
                            err
                        );
                    })
                    .ok()
            })
            .and_then(|code| {
                actix_web::http::StatusCode::from_u16(code)
                    .map_err(|err| {
                        logger::error!(
                            "Invalid HTTP status code parsed from connector_http_status_code: {:?}",
                            err
                        );
                    })
                    .ok()
            })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TraceHeaderConfig {
    pub header_name: String,
    pub id_reuse_strategy: router_env::IdReuse,
}

impl Default for TraceHeaderConfig {
    fn default() -> Self {
        Self {
            header_name: common_utils::consts::X_REQUEST_ID.to_string(),
            id_reuse_strategy: router_env::IdReuse::IgnoreIncoming,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WebhooksSettings {
    pub outgoing_enabled: bool,
    pub ignore_error: WebhookIgnoreErrorSettings,
    pub redis_lock_expiry_seconds: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct IncomingWebhooksSettings {
    pub mtls_verified_header: Option<String>,
    /// Deprecated in favour of `server.source_ip_header`, which takes precedence.
    pub source_ip_header: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WebhookTokenSettings {
    /// Maximum number of unverified candidate webhook tokens kept per merchant
    /// connector account; rotating beyond the bound evicts the oldest
    /// candidate, which stops verifying immediately.
    pub max_candidate_tokens: std::num::NonZeroUsize,
}

impl Default for WebhookTokenSettings {
    fn default() -> Self {
        const DEFAULT_MAX_CANDIDATE_TOKENS: std::num::NonZeroUsize =
            match std::num::NonZeroUsize::new(100) {
                Some(value) => value,
                // Unreachable: the literal is nonzero.
                None => std::num::NonZeroUsize::MIN,
            };
        Self {
            max_candidate_tokens: DEFAULT_MAX_CANDIDATE_TOKENS,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WebhookIgnoreErrorSettings {
    pub event_type: Option<bool>,
    pub payment_not_found: Option<bool>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct ApiKeys {
    /// Hex-encoded 32-byte long (64 characters long when hex-encoded) key used for calculating
    /// hashes of API keys
    pub hash_key: Secret<String>,

    // Specifies the number of days before API key expiry when email reminders should be sent
    #[cfg(feature = "email")]
    pub expiry_reminder_days: Vec<u8>,

    #[cfg(feature = "partial-auth")]
    pub checksum_auth_context: Secret<String>,

    #[cfg(feature = "partial-auth")]
    pub checksum_auth_key: Secret<String>,

    #[cfg(feature = "partial-auth")]
    pub enable_partial_auth: bool,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct DelayedSessionConfig {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connectors_with_delayed_session_response: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct WebhookSourceVerificationCall {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connectors_with_webhook_source_verification_call: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct BillingConnectorPaymentsSyncCall {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub billing_connectors_which_require_payment_sync: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct BillingConnectorInvoiceSyncCall {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub billing_connectors_which_requires_invoice_sync_call: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct BillingConnectorInvoiceRecordBackCall {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub billing_connectors_which_require_invoice_record_back_call: HashSet<enums::Connector>,
}

impl BillingConnectorInvoiceRecordBackCall {
    pub fn is_connector_eligible(&self, connector: enums::Connector) -> bool {
        self.billing_connectors_which_require_invoice_record_back_call
            .contains(&connector)
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct BillingConnectorDisputeRecordBackCall {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub billing_connectors_which_requires_dispute_record_back_call: HashSet<enums::Connector>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct ApplePayDecryptConfig {
    pub apple_pay_ppc: Secret<String>,
    pub apple_pay_ppc_key: Secret<String>,
    pub apple_pay_merchant_cert: Secret<String>,
    pub apple_pay_merchant_cert_key: Secret<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct PazeDecryptConfig {
    pub paze_private_key: Secret<String>,
    pub paze_private_key_passphrase: Secret<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct GooglePayDecryptConfig {
    pub google_pay_root_signing_keys: Secret<String>,
    /// Private key of Hyperswitch's own registered Google Pay gateway. Used by the
    /// `INTERNAL_GATEWAY` tokenization flow, where the merchant registers no key of its own.
    pub google_pay_private_key: Option<Secret<String>>,
    /// Google Pay Business Console merchant id used when an `INTERNAL_GATEWAY` merchant chooses
    /// not to supply one of its own. Not secret managed: it is sent to the SDK in the session
    /// response.
    pub google_pay_common_merchant_id: Option<Secret<String>>,
    /// Gateway identifier registered with Google, sent as
    /// `tokenizationSpecification.parameters.gateway` and used to derive the `gateway:<id>`
    /// recipient the token is signed against.
    pub google_pay_gateway_id: Option<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct LockerBasedRecipientConnectorList {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct ConnectorRequestReferenceIdConfig {
    pub merchant_ids_send_payment_id_as_connector_request_id: HashSet<id_type::MerchantId>,
    /// Optional granular allowlist of `<merchant_id>:<connector_name>` pairs
    /// (for example, `"merchant_a:nuvei"`). Unlike
    /// `merchant_ids_send_payment_id_as_connector_request_id`, entries here only apply
    /// to the specified connector and do not alter `attempt_id` creation or disable
    /// manual retries across other connectors.
    pub merchant_connector_pairs_send_payment_id_as_connector_request_id: HashSet<String>,
}

impl ConnectorRequestReferenceIdConfig {
    pub fn is_enabled_for_merchant_and_connector(
        &self,
        merchant_id: &id_type::MerchantId,
        connector_name: &str,
    ) -> bool {
        self.merchant_ids_send_payment_id_as_connector_request_id
            .contains(merchant_id)
            || self
                .merchant_connector_pairs_send_payment_id_as_connector_request_id
                .iter()
                .any(|entry| {
                    entry
                        .split_once(':')
                        .is_some_and(|(cfg_merchant_id, cfg_connector)| {
                            cfg_merchant_id.trim() == merchant_id.get_string_repr()
                                && cfg_connector.trim().eq_ignore_ascii_case(connector_name)
                        })
                })
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct UserAuthMethodSettings {
    pub encryption_key: Secret<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct NetworkTokenizationSupportedConnectors {
    #[serde(deserialize_with = "deserialize_hashset")]
    pub connector_list: HashSet<enums::Connector>,
}

/// Configuration structure for individual merchant advice code
#[derive(Debug, Deserialize, Clone)]
pub struct MerchantAdviceCodeConfig {
    pub recommended_action: common_enums::RecommendedAction,
    pub description: String,
}

/// Domain type for merchant advice code mappings
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct MerchantAdviceCodeMap(HashMap<String, MerchantAdviceCodeConfig>);

impl MerchantAdviceCodeMap {
    /// Get merchant advice code configuration for a specific advice code
    /// Pads single digit codes to double digit (e.g., "1" -> "01")
    pub fn get_config(&self, advice_code: &str) -> Option<&MerchantAdviceCodeConfig> {
        let padded_code = format!("{:0>2}", advice_code);
        self.0.get(&padded_code)
    }
}

/// Each network has its own field for direct lookup
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MerchantAdviceCodeLookupConfig {
    pub visa: Option<MerchantAdviceCodeMap>,
    pub mastercard: Option<MerchantAdviceCodeMap>,
}

impl MerchantAdviceCodeLookupConfig {
    /// Get merchant advice code configuration for a specific network and advice code
    pub fn get_config(
        &self,
        network: &common_enums::CardNetwork,
        advice_code: &str,
    ) -> Option<&MerchantAdviceCodeConfig> {
        match network {
            common_enums::CardNetwork::Visa => self.visa.as_ref()?.get_config(advice_code),
            common_enums::CardNetwork::Mastercard => {
                self.mastercard.as_ref()?.get_config(advice_code)
            }
            common_enums::CardNetwork::AmericanExpress
            | common_enums::CardNetwork::JCB
            | common_enums::CardNetwork::DinersClub
            | common_enums::CardNetwork::Discover
            | common_enums::CardNetwork::CartesBancaires
            | common_enums::CardNetwork::UnionPay
            | common_enums::CardNetwork::Interac
            | common_enums::CardNetwork::RuPay
            | common_enums::CardNetwork::Maestro
            | common_enums::CardNetwork::Star
            | common_enums::CardNetwork::Pulse
            | common_enums::CardNetwork::Accel
            | common_enums::CardNetwork::Nyce
            | common_enums::CardNetwork::Prop
            | common_enums::CardNetwork::PrivateLabel
            | common_enums::CardNetwork::Dinacard
            | common_enums::CardNetwork::AirPlus
            | common_enums::CardNetwork::Aurore
            | common_enums::CardNetwork::EftposAustralia
            | common_enums::CardNetwork::GeCapital
            | common_enums::CardNetwork::Uatp => None,
        }
    }
}

impl Settings<SecuredSecret> {
    pub fn new() -> ApplicationResult<Self> {
        Self::with_config_path(None)
    }

    pub fn with_config_path(config_path: Option<PathBuf>) -> ApplicationResult<Self> {
        // Configuration values are picked up in the following priority order (1 being least
        // priority):
        // 1. Defaults from the implementation of the `Default` trait.
        // 2. Values from config file. The config file accessed depends on the environment
        //    specified by the `RUN_ENV` environment variable. `RUN_ENV` can be one of
        //    `development`, `sandbox` or `production`. If nothing is specified for `RUN_ENV`,
        //    `/config/development.toml` file is read.
        // 3. Environment variables prefixed with `ROUTER` and each level separated by double
        //    underscores.
        //
        // Values in config file override the defaults in `Default` trait, and the values set using
        // environment variables override both the defaults and the config file values.

        let environment = env::which();
        let config_path = router_env::Config::config_path(&environment.to_string(), config_path);

        let config = router_env::Config::builder(&environment.to_string())
            .change_context(ApplicationError::ConfigurationError)?
            .add_source(File::from(config_path).required(false));

        #[cfg(feature = "v2")]
        let config = {
            let required_fields_config_file =
                router_env::Config::get_config_directory().join(REQUIRED_FIELDS_CONFIG_FILE);
            config.add_source(File::from(required_fields_config_file).required(false))
        };

        let environment_source = Environment::with_prefix("ROUTER")
            .try_parsing(true)
            .separator("__")
            .list_separator(",")
            .with_list_parse_key("log.telemetry.route_to_trace")
            .with_list_parse_key("redis.cluster_urls")
            .with_list_parse_key("events.kafka.brokers")
            .with_list_parse_key("connectors.supported.wallets")
            .with_list_parse_key("mandates.cross_currency_mit_supported_connectors.connector_list")
            .with_list_parse_key("report_download_config.process_tracker.email_bcc")
            .with_list_parse_key("report_download_config.process_tracker_reports")
            .with_list_parse_key("connector_request_reference_id_config.merchant_ids_send_payment_id_as_connector_request_id")
            .with_list_parse_key("connector_request_reference_id_config.merchant_connector_pairs_send_payment_id_as_connector_request_id");

        #[cfg(feature = "deja")]
        let environment_source =
            environment_source.with_list_parse_key("deja.recording.kafka.brokers");

        #[cfg(feature = "olap")]
        let environment_source = {
            use strum::IntoEnumIterator;
            analytics::reports::ReportKind::iter().fold(environment_source, |source, report| {
                source.with_list_parse_key(&format!(
                    "report_download_config.process_tracker.report_email_bcc.{report}"
                ))
            })
        };

        let config = config
            .add_source(environment_source)
            .build()
            .change_context(ApplicationError::ConfigurationError)?;

        let mut settings: Self = serde_path_to_error::deserialize(config)
            .attach_printable("Unable to deserialize application configuration")
            .change_context(ApplicationError::ConfigurationError)?;
        #[cfg(feature = "v1")]
        {
            settings.required_fields = RequiredFields::new(&settings.bank_config);
        }
        Ok(settings)
    }

    pub fn validate(&self) -> ApplicationResult<()> {
        self.server.validate()?;
        self.master_database.get_inner().validate()?;
        if let Some(accounts_database) = &self.accounts_database {
            accounts_database.get_inner().validate()?;
        }
        if let Some(global_database) = &self.global_database {
            global_database.get_inner().validate()?;
        }
        #[cfg(feature = "olap")]
        self.replica_database.get_inner().validate()?;

        // The logger may not yet be initialized when validating the application configuration
        #[allow(clippy::print_stderr)]
        self.redis.validate().map_err(|error| {
            eprintln!("{error}");
            ApplicationError::InvalidConfigurationValueError("Redis configuration".into())
        })?;

        if self.log.file.enabled {
            if self.log.file.file_name.is_default_or_empty() {
                return Err(error_stack::Report::from(
                    ApplicationError::InvalidConfigurationValueError(
                        "log file name must not be empty".into(),
                    ),
                ));
            }

            if self.log.file.path.is_default_or_empty() {
                return Err(error_stack::Report::from(
                    ApplicationError::InvalidConfigurationValueError(
                        "log directory path must not be empty".into(),
                    ),
                ));
            }
        }
        self.secrets.get_inner().validate()?;
        self.locker.validate()?;
        self.connectors.validate("connectors")?;
        self.sage.get_inner().validate()?;
        self.cors.validate()?;
        self.user.validate()?;

        self.scheduler
            .as_ref()
            .map(|scheduler_settings| scheduler_settings.validate())
            .transpose()?;
        #[cfg(feature = "kv_store")]
        self.drainer.validate()?;
        self.api_keys.get_inner().validate()?;

        self.file_storage
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.to_string()))?;

        self.crm
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.to_string()))?;

        self.lock_settings.validate()?;
        self.events.validate()?;

        #[cfg(feature = "olap")]
        self.opensearch.validate()?;

        self.encryption_management
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.into()))?;

        self.secrets_management
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.into()))?;
        self.generic_link.payment_method_collect.validate()?;
        self.generic_link.payout_link.validate()?;

        #[cfg(feature = "v2")]
        self.cell_information.validate()?;
        self.network_tokenization_service
            .as_ref()
            .map(|x| x.get_inner().validate())
            .transpose()?;

        self.offer_engine
            .as_ref()
            .map(|offer_engine| offer_engine.get_inner().validate())
            .transpose()?;

        self.account_updater
            .as_ref()
            .map(|account_updater| account_updater.get_inner().validate())
            .transpose()?;

        self.agentic_payments
            .as_ref()
            .map(|agentic_payments| agentic_payments.validate())
            .transpose()?;

        self.paze_decrypt_keys
            .as_ref()
            .map(|x| x.get_inner().validate())
            .transpose()?;

        self.google_pay_decrypt_keys
            .as_ref()
            .map(|x| x.get_inner().validate())
            .transpose()?;

        self.key_manager.get_inner().validate()?;
        #[cfg(feature = "email")]
        self.email
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.into()))?;

        self.theme
            .storage
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.to_string()))?;

        self.platform.validate()?;

        self.open_router.validate()?;

        // Validate gRPC client settings
        #[cfg(feature = "revenue_recovery")]
        self.grpc_client
            .recovery_decider_client
            .as_ref()
            .map(|config| config.validate())
            .transpose()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.to_string()))?;

        self.superposition
            .get_inner()
            .validate()
            .map_err(|err| ApplicationError::InvalidConfigurationValueError(err.to_string()))?;

        Ok(())
    }
}

impl Settings<RawSecret> {
    /// Returns the header carrying the client IP, falling back to the deprecated
    /// `incoming_webhooks.source_ip_header` if `server.source_ip_header` is not configured.
    pub fn source_ip_header(&self) -> Option<&str> {
        self.server
            .source_ip_header
            .as_deref()
            .or(self.incoming_webhooks.source_ip_header.as_deref())
    }

    #[cfg(feature = "kv_store")]
    pub fn is_kv_soft_kill_mode(&self) -> bool {
        self.kv_config.soft_kill.unwrap_or(false)
    }

    #[cfg(not(feature = "kv_store"))]
    pub fn is_kv_soft_kill_mode(&self) -> bool {
        false
    }

    /// Returns the accounts database config, falling back to `master_database` if
    /// `accounts_database` is not configured.
    pub fn accounts_database_config(&self) -> Database {
        self.accounts_database
            .clone()
            .map(SecretStateContainer::into_inner)
            .unwrap_or_else(|| self.master_database.clone().into_inner())
    }

    /// Returns the global database config, falling back to `master_database` if
    /// `global_database` is not configured.
    pub fn global_database_config(&self) -> Database {
        self.global_database
            .clone()
            .map(SecretStateContainer::into_inner)
            .unwrap_or_else(|| self.master_database.clone().into_inner())
    }
}

#[cfg(feature = "payouts")]
#[derive(Debug, Deserialize, Clone, Default)]
pub struct Payouts {
    pub payout_eligibility: bool,
    #[serde(default)]
    pub required_fields: PayoutRequiredFields,
}

#[derive(Debug, Clone, Default)]
pub struct LockSettings {
    pub redis_lock_expiry_seconds: u32,
    pub delay_between_retries_in_milliseconds: u32,
    pub lock_retries: u32,
}

impl<'de> Deserialize<'de> for LockSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Inner {
            redis_lock_expiry_seconds: u32,
            delay_between_retries_in_milliseconds: u32,
        }

        let Inner {
            redis_lock_expiry_seconds,
            delay_between_retries_in_milliseconds,
        } = Inner::deserialize(deserializer)?;
        let redis_lock_expiry_milliseconds = redis_lock_expiry_seconds * 1000;
        Ok(Self {
            redis_lock_expiry_seconds,
            delay_between_retries_in_milliseconds,
            lock_retries: redis_lock_expiry_milliseconds / delay_between_retries_in_milliseconds,
        })
    }
}

#[cfg(feature = "olap")]
#[derive(Debug, Deserialize, Clone, Default)]
pub struct ConnectorOnboarding {
    pub paypal: PayPalOnboarding,
}

#[cfg(feature = "olap")]
#[derive(Debug, Deserialize, Clone, Default)]
pub struct PayPalOnboarding {
    pub client_id: Secret<String>,
    pub client_secret: Secret<String>,
    pub partner_id: Secret<String>,
    pub enabled: bool,
}

#[cfg(feature = "tls")]
#[derive(Debug, Deserialize, Clone)]
pub struct ServerTls {
    /// Port to host the TLS secure server on
    pub port: u16,
    /// Use a different host (optional) (defaults to the host provided in [`Server`] config)
    pub host: Option<String>,
    /// private key file path associated with TLS (path to the private key file (`pem` format))
    pub private_key: PathBuf,
    /// certificate file associated with TLS (path to the certificate file (`pem` format))
    pub certificate: PathBuf,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct CellInformation {
    pub id: id_type::CellId,
}

impl Default for CellInformation {
    fn default() -> Self {
        // We provide a static default cell id for constructing application settings.
        // This will only panic at application startup if we're unable to construct the default,
        // around the time of deserializing application settings.
        // And a panic at application startup is considered acceptable.
        #[allow(clippy::expect_used)]
        let cell_id =
            id_type::CellId::from_string("00").expect("Failed to create a default for Cell Id");
        Self { id: cell_id }
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct ThemeSettings {
    pub storage: FileStorageConfig,
    pub email_config: EmailThemeConfig,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            storage: FileStorageConfig::default(),
            email_config: EmailThemeConfig {
                entity_name: SafeString::default(),
                #[allow(clippy::expect_used)]
                entity_logo_url: Url::wrap(
                    url::Url::parse("https://example.com/Logo.png")
                        .expect("Failed to parse default email entity logo URL"),
                ),
                primary_color: SafeString::default(),
                foreground_color: SafeString::default(),
                background_color: SafeString::default(),
            },
        }
    }
}

fn deserialize_hashmap_inner<K, V>(
    value: HashMap<String, String>,
) -> Result<HashMap<K, HashSet<V>>, String>
where
    K: Eq + std::str::FromStr + std::hash::Hash,
    V: Eq + std::str::FromStr + std::hash::Hash,
    <K as std::str::FromStr>::Err: std::fmt::Display,
    <V as std::str::FromStr>::Err: std::fmt::Display,
{
    let (values, errors) = value
        .into_iter()
        .map(
            |(k, v)| match (K::from_str(k.trim()), deserialize_hashset_inner(v)) {
                (Err(error), _) => Err(format!(
                    "Unable to deserialize `{}` as `{}`: {error}",
                    k,
                    std::any::type_name::<K>()
                )),
                (_, Err(error)) => Err(error),
                (Ok(key), Ok(value)) => Ok((key, value)),
            },
        )
        .fold(
            (HashMap::new(), Vec::new()),
            |(mut values, mut errors), result| match result {
                Ok((key, value)) => {
                    values.insert(key, value);
                    (values, errors)
                }
                Err(error) => {
                    errors.push(error);
                    (values, errors)
                }
            },
        );
    if !errors.is_empty() {
        Err(format!("Some errors occurred:\n{}", errors.join("\n")))
    } else {
        Ok(values)
    }
}

fn deserialize_hashmap<'a, D, K, V>(deserializer: D) -> Result<HashMap<K, HashSet<V>>, D::Error>
where
    D: serde::Deserializer<'a>,
    K: Eq + std::str::FromStr + std::hash::Hash,
    V: Eq + std::str::FromStr + std::hash::Hash,
    <K as std::str::FromStr>::Err: std::fmt::Display,
    <V as std::str::FromStr>::Err: std::fmt::Display,
{
    use serde::de::Error;
    deserialize_hashmap_inner(<HashMap<String, String>>::deserialize(deserializer)?)
        .map_err(D::Error::custom)
}

fn deserialize_hashset_inner<T>(value: impl AsRef<str>) -> Result<HashSet<T>, String>
where
    T: Eq + std::str::FromStr + std::hash::Hash,
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    let (values, errors) = value
        .as_ref()
        .trim()
        .split(',')
        .map(|s| {
            T::from_str(s.trim()).map_err(|error| {
                format!(
                    "Unable to deserialize `{}` as `{}`: {error}",
                    s.trim(),
                    std::any::type_name::<T>()
                )
            })
        })
        .fold(
            (HashSet::new(), Vec::new()),
            |(mut values, mut errors), result| match result {
                Ok(t) => {
                    values.insert(t);
                    (values, errors)
                }
                Err(error) => {
                    errors.push(error);
                    (values, errors)
                }
            },
        );
    if !errors.is_empty() {
        Err(format!("Some errors occurred:\n{}", errors.join("\n")))
    } else {
        Ok(values)
    }
}

fn deserialize_hashset<'a, D, T>(deserializer: D) -> Result<HashSet<T>, D::Error>
where
    D: serde::Deserializer<'a>,
    T: Eq + std::str::FromStr + std::hash::Hash,
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    use serde::de::Error;

    deserialize_hashset_inner(<String>::deserialize(deserializer)?).map_err(D::Error::custom)
}

fn deserialize_optional_hashset<'a, D, T>(deserializer: D) -> Result<Option<HashSet<T>>, D::Error>
where
    D: serde::Deserializer<'a>,
    T: Eq + std::str::FromStr + std::hash::Hash,
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    use serde::de::Error;

    <Option<String>>::deserialize(deserializer).map(|value| {
        value.map_or(Ok(None), |inner: String| {
            let list = deserialize_hashset_inner(inner).map_err(D::Error::custom)?;
            match list.len() {
                0 => Ok(None),
                _ => Ok(Some(list)),
            }
        })
    })?
}

fn deserialize_merchant_ids_inner(
    value: impl AsRef<str>,
) -> Result<HashSet<id_type::MerchantId>, String> {
    let (values, errors) = value
        .as_ref()
        .trim()
        .split(',')
        .map(|s| {
            let trimmed = s.trim();
            id_type::MerchantId::wrap(trimmed.to_owned()).map_err(|error| {
                format!("Unable to deserialize `{trimmed}` as `MerchantId`: {error}")
            })
        })
        .fold(
            (HashSet::new(), Vec::new()),
            |(mut values, mut errors), result| match result {
                Ok(t) => {
                    values.insert(t);
                    (values, errors)
                }
                Err(error) => {
                    errors.push(error);
                    (values, errors)
                }
            },
        );

    if !errors.is_empty() {
        Err(format!("Some errors occurred:\n{}", errors.join("\n")))
    } else {
        Ok(values)
    }
}

fn deserialize_merchant_ids<'de, D>(
    deserializer: D,
) -> Result<HashSet<id_type::MerchantId>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    deserialize_merchant_ids_inner(s).map_err(serde::de::Error::custom)
}

impl<'de> Deserialize<'de> for TenantConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Inner {
            base_url: String,
            #[serde(default)]
            mtls_base_url: Option<String>,
            schema: String,
            accounts_schema: String,
            redis_key_prefix: String,
            clickhouse_database: String,
            user: TenantUserConfig,
        }

        let hashmap = <HashMap<id_type::TenantId, Inner>>::deserialize(deserializer)?;

        Ok(Self(
            hashmap
                .into_iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        Tenant {
                            tenant_id: key,
                            base_url: value.base_url,
                            mtls_base_url: value.mtls_base_url,
                            schema: value.schema,
                            accounts_schema: value.accounts_schema,
                            redis_key_prefix: value.redis_key_prefix,
                            clickhouse_database: value.clickhouse_database,
                            user: value.user,
                        },
                    )
                })
                .collect(),
        ))
    }
}

#[cfg(test)]
mod hashmap_deserialization_test {
    use std::collections::{HashMap, HashSet};

    use serde::de::{
        value::{Error as ValueError, MapDeserializer},
        IntoDeserializer,
    };

    use super::deserialize_hashmap;

    #[test]
    fn test_payment_method_and_payment_method_types() {
        use diesel_models::enums::{PaymentMethod, PaymentMethodType};

        let input_map: HashMap<String, String> = HashMap::from([
            ("bank_transfer".to_string(), "ach,bacs".to_string()),
            ("wallet".to_string(), "paypal,venmo".to_string()),
        ]);
        let deserializer: MapDeserializer<
            '_,
            std::collections::hash_map::IntoIter<String, String>,
            ValueError,
        > = input_map.into_deserializer();
        let result = deserialize_hashmap::<'_, _, PaymentMethod, PaymentMethodType>(deserializer);
        let expected_result = HashMap::from([
            (
                PaymentMethod::BankTransfer,
                HashSet::from([PaymentMethodType::Ach, PaymentMethodType::Bacs]),
            ),
            (
                PaymentMethod::Wallet,
                HashSet::from([PaymentMethodType::Paypal, PaymentMethodType::Venmo]),
            ),
        ]);

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), expected_result);
    }

    #[test]
    fn test_payment_method_and_payment_method_types_with_spaces() {
        use diesel_models::enums::{PaymentMethod, PaymentMethodType};

        let input_map: HashMap<String, String> = HashMap::from([
            (" bank_transfer ".to_string(), " ach , bacs ".to_string()),
            ("wallet ".to_string(), " paypal , pix , venmo ".to_string()),
        ]);
        let deserializer: MapDeserializer<
            '_,
            std::collections::hash_map::IntoIter<String, String>,
            ValueError,
        > = input_map.into_deserializer();
        let result = deserialize_hashmap::<'_, _, PaymentMethod, PaymentMethodType>(deserializer);
        let expected_result = HashMap::from([
            (
                PaymentMethod::BankTransfer,
                HashSet::from([PaymentMethodType::Ach, PaymentMethodType::Bacs]),
            ),
            (
                PaymentMethod::Wallet,
                HashSet::from([
                    PaymentMethodType::Paypal,
                    PaymentMethodType::Pix,
                    PaymentMethodType::Venmo,
                ]),
            ),
        ]);

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), expected_result);
    }

    #[test]
    fn test_payment_method_deserializer_error() {
        use diesel_models::enums::{PaymentMethod, PaymentMethodType};

        let input_map: HashMap<String, String> = HashMap::from([
            ("unknown".to_string(), "ach,bacs".to_string()),
            ("wallet".to_string(), "paypal,unknown".to_string()),
        ]);
        let deserializer: MapDeserializer<
            '_,
            std::collections::hash_map::IntoIter<String, String>,
            ValueError,
        > = input_map.into_deserializer();
        let result = deserialize_hashmap::<'_, _, PaymentMethod, PaymentMethodType>(deserializer);

        assert!(result.is_err());
    }
}

#[cfg(test)]
mod hashset_deserialization_test {
    use std::collections::HashSet;

    use serde::de::{
        value::{Error as ValueError, StrDeserializer},
        IntoDeserializer,
    };

    use super::deserialize_hashset;

    #[test]
    fn test_payment_method_hashset_deserializer() {
        use diesel_models::enums::PaymentMethod;

        let deserializer: StrDeserializer<'_, ValueError> = "wallet,card".into_deserializer();
        let payment_methods = deserialize_hashset::<'_, _, PaymentMethod>(deserializer);
        let expected_payment_methods = HashSet::from([PaymentMethod::Wallet, PaymentMethod::Card]);

        assert!(payment_methods.is_ok());
        assert_eq!(payment_methods.unwrap(), expected_payment_methods);
    }

    #[test]
    fn test_payment_method_hashset_deserializer_with_spaces() {
        use diesel_models::enums::PaymentMethod;

        let deserializer: StrDeserializer<'_, ValueError> =
            "wallet, card, bank_debit".into_deserializer();
        let payment_methods = deserialize_hashset::<'_, _, PaymentMethod>(deserializer);
        let expected_payment_methods = HashSet::from([
            PaymentMethod::Wallet,
            PaymentMethod::Card,
            PaymentMethod::BankDebit,
        ]);

        assert!(payment_methods.is_ok());
        assert_eq!(payment_methods.unwrap(), expected_payment_methods);
    }

    #[test]
    fn test_payment_method_hashset_deserializer_error() {
        use diesel_models::enums::PaymentMethod;

        let deserializer: StrDeserializer<'_, ValueError> =
            "wallet, card, unknown".into_deserializer();
        let payment_methods = deserialize_hashset::<'_, _, PaymentMethod>(deserializer);

        assert!(payment_methods.is_err());
    }

    #[test]
    fn test_connector_request_reference_id_config_lookup() {
        let merchant_a = id_type::MerchantId::wrap("merchant_a".to_owned()).unwrap();
        let merchant_b = id_type::MerchantId::wrap("merchant_b".to_owned()).unwrap();
        let merchant_legacy = id_type::MerchantId::wrap("merchant_legacy".to_owned()).unwrap();
        let merchant_a_upper = id_type::MerchantId::wrap("Merchant_A".to_owned()).unwrap();

        let config = ConnectorRequestReferenceIdConfig {
            merchant_ids_send_payment_id_as_connector_request_id: HashSet::from([
                merchant_legacy.clone(),
            ]),
            merchant_connector_pairs_send_payment_id_as_connector_request_id: HashSet::from([
                " merchant_a : Nuvei ".to_owned(),
                "malformed_entry_without_colon".to_owned(),
            ]),
        };

        // Legacy merchant-level allowlist matches any connector
        assert!(config.is_enabled_for_merchant_and_connector(&merchant_legacy, "nuvei"));
        assert!(config.is_enabled_for_merchant_and_connector(&merchant_legacy, "worldpayxml"));

        // Granular pair matches only the configured merchant (case-sensitive) and connector (case-insensitive)
        assert!(config.is_enabled_for_merchant_and_connector(&merchant_a, "nuvei"));
        assert!(config.is_enabled_for_merchant_and_connector(&merchant_a, "Nuvei"));
        assert!(!config.is_enabled_for_merchant_and_connector(&merchant_a, "worldpayxml"));
        assert!(!config.is_enabled_for_merchant_and_connector(&merchant_a_upper, "nuvei"));
        assert!(!config.is_enabled_for_merchant_and_connector(&merchant_b, "nuvei"));
        assert!(!config.is_enabled_for_merchant_and_connector(
            &merchant_b,
            "malformed_entry_without_colon"
        ));
    }
}
