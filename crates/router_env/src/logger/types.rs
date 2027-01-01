//! Types.

use serde::Deserialize;
use strum::{Display, EnumString};
pub use tracing::{
    field::{Field, Visit},
    Level, Value,
};

/// Category and tag of log event.
///
/// Don't hesitate to add your variant if it is missing here.
#[derive(Debug, Default, Deserialize, Clone, Display, EnumString)]
pub enum Tag {
    /// General.
    #[default]
    General,

    /// Redis: get.
    RedisGet,
    /// Redis: set.
    RedisSet,

    /// API: incoming web request.
    ApiIncomingRequest,
    /// API: outgoing web request.
    ApiOutgoingRequest,

    /// Data base: create.
    DbCreate,
    /// Data base: read.
    DbRead,
    /// Data base: updare.
    DbUpdate,
    /// Data base: delete.
    DbDelete,
    /// Begin Request
    BeginRequest,
    /// End Request
    EndRequest,

    /// Call initiated to connector.
    InitiatedToConnector,

    /// Event: general.
    Event,

    /// Compatibility Layer Request
    CompatibilityLayerRequest,
}

/// API Flow
#[derive(Debug, Display, Clone, PartialEq, Eq)]
pub enum Flow {
    /// Health check
    HealthCheck,
    /// Deep health Check
    DeepHealthCheck,
    /// Offer Engine connectivity check (dev/admin only)
    OfferEngineConnectivityCheck,
    /// Browse the offers available to a merchant
    OfferEngineBrowseOffers,
    /// OIDC Discovery endpoint
    OidcDiscovery,
    /// OIDC JWKS endpoint
    OidcJwks,
    /// OIDC Authorize endpoint
    OidcAuthorize,
    /// OIDC Token endpoint
    OidcToken,
    /// Organization create flow
    OrganizationCreate,
    /// Organization retrieve flow
    OrganizationRetrieve,
    /// Organization update flow
    OrganizationUpdate,
    /// Merchants account create flow.
    MerchantsAccountCreate,
    /// Merchants account retrieve flow.
    MerchantsAccountRetrieve,
    /// Merchants account update flow.
    MerchantsAccountUpdate,
    /// Merchants account delete flow.
    MerchantsAccountDelete,
    /// Merchant Connectors create flow.
    MerchantConnectorsCreate,
    /// Merchant Connectors retrieve flow.
    MerchantConnectorsRetrieve,
    /// Merchant account list
    MerchantAccountList,
    /// Merchant Connectors update flow.
    MerchantConnectorsUpdate,
    /// Merchant connector webhook token generate flow.
    ConnectorWebhookTokenGenerate,
    /// Merchant connector webhook token rotate flow.
    ConnectorWebhookTokenRotate,
    /// Merchant connector webhook token revoke flow.
    ConnectorWebhookTokenRevoke,
    /// Merchant Connectors delete flow.
    MerchantConnectorsDelete,
    /// Generate a hierarchical resource (e.g. Apple Pay certificate CSR) flow.
    HierarchicalResourcesGenerate,
    /// Upload a hierarchical resource's signed certificate flow.
    HierarchicalResourcesUpload,
    /// List hierarchical resources / get effective linked value flow.
    HierarchicalResourcesList,
    /// Link a hierarchical resource to an entity (MCA/profile/merchant_account) flow.
    HierarchicalResourcesLink,
    /// Merchant Connectors list flow.
    MerchantConnectorsList,
    /// Merchant Transfer Keys
    MerchantTransferKey,
    /// Merchant Connector Webhook register flow.
    MerchantConnectorWebhookRegister,
    /// Merchant Connector Webhook list flow.
    MerchantConnectorWebhookList,
    /// Merchant Connector Webhook HMAC key generation flow.
    MerchantConnectorWebhookGenerateSecret,
    /// ConfigKey create flow.
    ConfigKeyCreate,
    /// ConfigKey fetch flow.
    ConfigKeyFetch,
    /// Enable platform account flow.
    EnablePlatformAccount,
    /// ConfigKey Update flow.
    ConfigKeyUpdate,
    /// ConfigKey Delete flow.
    ConfigKeyDelete,
    /// Customers create flow.
    CustomersCreate,
    /// Customers retrieve flow.
    CustomersRetrieve,
    /// Customers retrieve by reference id flow.
    CustomersRetrieveByReferenceId,
    /// Customers update flow.
    CustomersUpdate,
    /// Customers delete flow.
    CustomersDelete,
    /// Customers get mandates flow.
    CustomersGetMandates,
    /// Customers global id migration flow.
    CustomersGlobalIdMigration,
    /// Create a v2 client secret.
    ClientSecretCreate,
    /// Delete a v2 client secret.
    ClientSecretDelete,
    /// Mandates retrieve flow.
    MandatesRetrieve,
    /// Mandates revoke flow.
    MandatesRevoke,
    /// Mandates list flow.
    MandatesList,
    /// Payment methods create flow.
    PaymentMethodsCreate,
    /// Payment methods migrate flow.
    PaymentMethodsMigrate,
    /// Modular Payment methods migrate flow.
    ModularPaymentMethodsMigrate,
    /// Payment methods batch update flow.
    PaymentMethodsBatchUpdate,
    /// Payment methods batch retrieve flow.
    PaymentMethodsBatchRetrieve,
    /// Payment methods list flow.
    PaymentMethodsList,
    /// Payment method save flow
    PaymentMethodSave,
    /// Get token details using temporary token
    PaymentMethodGetTokenDetails,
    /// Customer payment methods list flow.
    CustomerPaymentMethodsList,
    /// Payment methods token data get flow.
    GetPaymentMethodTokenData,
    /// List Customers for a merchant
    CustomersList,
    ///List Customers for a merchant with constraints.
    CustomersListWithConstraints,
    /// Retrieve countries and currencies for connector and payment method
    ListCountriesCurrencies,
    /// Payment method create collect link flow.
    PaymentMethodCollectLink,
    /// Payment methods retrieve flow.
    PaymentMethodsRetrieve,
    /// Payment methods retrieve OLAP flow.
    PaymentMethodsRetrieveOlap,
    /// Payment methods update flow.
    PaymentMethodsUpdate,
    /// Payment methods connector mandate revoke flow.
    PaymentMethodsConnectorMandateRevoke,
    /// Payment methods delete flow.
    PaymentMethodsDelete,
    /// Network token status check flow.
    NetworkTokenStatusCheck,
    /// Network token eligibility check flow.
    NetworkTokenEligibilityCheck,
    /// Default Payment method flow.
    DefaultPaymentMethodsSet,
    /// Payments create flow.
    PaymentsCreate,
    /// Payments Retrieve flow.
    PaymentsRetrieve,
    /// Payments Retrieve force sync flow.
    PaymentsRetrieveForceSync,
    /// Payments Retrieve using merchant reference id
    PaymentsRetrieveUsingMerchantReferenceId,
    /// Payments update flow.
    PaymentsUpdate,
    /// Payments confirm flow.
    PaymentsConfirm,
    /// Payments capture flow.
    PaymentsCapture,
    /// Payments cancel flow.
    PaymentsCancel,
    /// Payments cancel post capture flow.
    PaymentsCancelPostCapture,
    /// Payments cancel post capture sync flow.
    PaymentsCancelPostCaptureSync,
    /// Payments approve flow.
    PaymentsApprove,
    /// Payments reject flow.
    PaymentsReject,
    /// Payments Session Token flow
    PaymentsSessionToken,
    /// Payments start flow.
    PaymentsStart,
    /// Payments list flow.
    PaymentsList,
    /// Aggregated payments list flow for a platform across its connected merchants.
    PlatformPaymentsList,
    /// Aggregated payments filter-values flow for a platform across its connected merchants.
    PlatformPaymentsFilters,
    /// Payments filters flow
    PaymentsFilters,
    /// Payments aggregates flow
    PaymentsAggregate,
    /// Payments Create Intent flow
    PaymentsCreateIntent,
    /// Payments Get Intent flow
    PaymentsGetIntent,
    /// Payments Update Intent flow
    PaymentsUpdateIntent,
    /// Payments confirm intent flow
    PaymentsConfirmIntent,
    /// Payments create and confirm intent flow
    PaymentsCreateAndConfirmIntent,
    /// Payment attempt list flow
    PaymentAttemptsList,
    #[cfg(feature = "payouts")]
    /// Payouts create flow
    PayoutsCreate,
    #[cfg(feature = "payouts")]
    /// Payouts retrieve flow.
    PayoutsRetrieve,
    #[cfg(feature = "payouts")]
    /// Payouts update flow.
    PayoutsUpdate,
    /// Payouts confirm flow.
    PayoutsConfirm,
    #[cfg(feature = "payouts")]
    /// Payouts cancel flow.
    PayoutsCancel,
    #[cfg(feature = "payouts")]
    /// Payouts fulfill flow.
    PayoutsFulfill,
    #[cfg(feature = "payouts")]
    /// Payouts accept flow.
    PayoutsAccept,
    #[cfg(feature = "payouts")]
    /// Payouts reject flow.
    PayoutsReject,
    #[cfg(feature = "payouts")]
    /// Payouts list flow.
    PayoutsList,
    #[cfg(feature = "payouts")]
    /// Payouts filter flow.
    PayoutsFilter,
    /// Payouts accounts flow.
    PayoutsAccounts,
    /// Payout link initiate flow
    PayoutLinkInitiate,
    /// Payments Redirect flow
    PaymentsRedirect,
    /// Payemnts Complete Authorize Flow
    PaymentsCompleteAuthorize,
    /// Refunds create flow.
    RefundsCreate,
    /// Refunds retrieve flow.
    RefundsRetrieve,
    /// Refunds retrieve force sync flow.
    RefundsRetrieveForceSync,
    /// Refunds update flow.
    RefundsUpdate,
    /// Refunds reverse flow.
    RefundsReverse,
    /// Refunds list flow.
    RefundsList,
    /// Aggregated refunds list flow for a platform across its connected merchants.
    PlatformRefundsList,
    /// Aggregated refunds filter-values flow for a platform across its connected merchants.
    PlatformRefundsFilters,
    /// Refunds filters flow
    RefundsFilters,
    /// Refunds aggregates flow
    RefundsAggregate,
    // Retrieve forex flow.
    RetrieveForexFlow,
    /// Routing create flow,
    RoutingCreateConfig,
    /// Routing link config
    RoutingLinkConfig,
    /// Routing link config
    RoutingUnlinkConfig,
    /// Routing retrieve config
    RoutingRetrieveConfig,
    /// Decision engine merchant SSO redirect
    DecisionEngineSsoRedirect,
    /// Routing retrieve active config
    RoutingRetrieveActiveConfig,
    /// Routing retrieve default config
    RoutingRetrieveDefaultConfig,
    /// Routing retrieve dictionary
    RoutingRetrieveDictionary,
    /// Rule migration for decision-engine
    DecisionEngineRuleMigration,
    /// Migration status report for decision-engine
    DecisionEngineMigrationStatus,
    /// Routing update config
    RoutingUpdateConfig,
    /// Routing update default config
    RoutingUpdateDefaultConfig,
    /// Routing delete config
    RoutingDeleteConfig,
    /// Subscription create flow,
    CreateSubscription,
    /// Subscription get items flow,
    GetSubscriptionItemsForSubscription,
    /// Subscription confirm flow,
    ConfirmSubscription,
    /// Subscription create and confirm flow,
    CreateAndConfirmSubscription,
    /// Get Subscription flow
    GetSubscription,
    /// Update Subscription flow
    UpdateSubscription,
    /// Get Subscription estimate flow
    GetSubscriptionEstimate,
    /// Pause Subscription flow
    PauseSubscription,
    /// Resume Subscription flow
    ResumeSubscription,
    /// Cancel Subscription flow
    CancelSubscription,
    /// Create dynamic routing
    CreateDynamicRoutingConfig,
    /// Toggle dynamic routing
    ToggleDynamicRouting,
    /// Update dynamic routing config
    UpdateDynamicRoutingConfigs,
    /// Add a card issuer to the catalog
    AddCardIssuer,
    /// Update a card issuer in the catalog
    UpdateCardIssuer,
    /// Delete a card issuer from the catalog
    DeleteCardIssuer,
    /// List card issuers from the catalog
    ListCardIssuers,
    /// Add record to blocklist
    AddToBlocklist,
    /// Delete record from blocklist
    DeleteFromBlocklist,
    /// List entries from blocklist
    ListBlocklist,
    /// Toggle blocklist for merchant
    ToggleBlocklistGuard,
    /// Bulk upload blocklist entries via CSV
    BatchBlocklistUpload,
    /// Get status of a batch blocklist upload job
    GetBatchBlocklistJobStatus,
    /// List batch blocklist upload jobs for a merchant
    ListBatchBlocklistJobs,
    /// Get blocklist entry counts, broken down by fingerprint length
    GetBlocklistCount,
    /// Look up whether a value is present in the blocklist
    LookupBlocklistEntry,
    /// Start a CSV export of the blocklist
    CreateBlocklistExport,
    /// Clone a profile's blocklist entries onto other profiles
    CloneBlocklistEntries,
    /// Incoming Webhook Receive
    IncomingWebhookReceive,
    /// Recovery incoming webhook receive
    RecoveryIncomingWebhookReceive,
    /// Validate payment method flow
    ValidatePaymentMethod,
    /// API Key create flow
    ApiKeyCreate,
    /// API Key retrieve flow
    ApiKeyRetrieve,
    /// API Key update flow
    ApiKeyUpdate,
    /// API Key revoke flow
    ApiKeyRevoke,
    /// API Key list flow
    ApiKeyList,
    /// Dispute Retrieve flow
    DisputesRetrieve,
    /// Dispute List flow
    DisputesList,
    /// Dispute Filters flow
    DisputesFilters,
    /// Aggregated disputes list flow for a platform across its connected merchants.
    PlatformDisputesList,
    /// Aggregated disputes filter-values flow for a platform across its connected merchants.
    PlatformDisputesFilters,
    /// Cards Info flow
    CardsInfo,
    /// Create File flow
    CreateFile,
    /// Delete File flow
    DeleteFile,
    /// Retrieve File flow
    RetrieveFile,
    /// Dispute Evidence submission flow
    DisputesEvidenceSubmit,
    /// Create Config Key flow
    CreateConfigKey,
    /// Attach Dispute Evidence flow
    AttachDisputeEvidence,
    /// Delete Dispute Evidence flow
    DeleteDisputeEvidence,
    /// Disputes aggregate flow
    DisputesAggregate,
    /// Retrieve Dispute Evidence flow
    RetrieveDisputeEvidence,
    /// Invalidate cache flow
    CacheInvalidate,
    /// Payment Link Retrieve flow
    PaymentLinkRetrieve,
    /// payment Link Initiate flow
    PaymentLinkInitiate,
    /// payment Link Initiate flow
    PaymentSecureLinkInitiate,
    /// Payment Link List flow
    PaymentLinkList,
    /// Payment Link Status
    PaymentLinkStatus,
    /// Payment Link Create flow
    PaymentLinkCreate,
    /// Create a profile
    ProfileCreate,
    /// Update a profile
    ProfileUpdate,
    /// Retrieve a profile
    ProfileRetrieve,
    /// Delete a profile
    ProfileDelete,
    /// List all the profiles for a merchant
    ProfileList,
    /// Different verification flows
    Verification,
    /// Rust locker migration
    RustLockerMigration,
    /// Gsm Rule Creation flow
    GsmRuleCreate,
    /// Gsm Rule Retrieve flow
    GsmRuleRetrieve,
    /// Gsm Rule Update flow
    GsmRuleUpdate,
    /// Apple pay certificates migration
    ApplePayCertificatesMigration,
    /// Gsm Rule Delete flow
    GsmRuleDelete,
    /// Mint a sage session for the dashboard user.
    LaunchSage,
    /// User Sign Up
    UserSignUp,
    /// User Sign Up
    UserSignUpWithMerchantId,
    /// Convert Organization to Platform
    ConvertOrganizationToPlatform,
    /// Retrieve the IP allowlist of a merchant's API keys
    MerchantIpAllowlistRetrieve,
    /// Retrieve the IP allowlist of an organization's merchant API keys
    OrganizationIpAllowlistRetrieve,
    /// Add or remove entries of, or change the status of, the IP restriction policy of a merchant's
    /// API keys
    MerchantIpAllowlistUpdate,
    /// Add or remove entries of, or change the status of, the IP restriction policy of an
    /// organization's merchant API keys
    OrganizationIpAllowlistUpdate,
    /// User Sign In
    UserSignIn,
    /// User transfer key
    UserTransferKey,
    /// User connect account
    UserConnectAccount,
    /// User connect account v2
    UserConnectAccountV2,
    /// Upsert Decision Manager Config
    DecisionManagerUpsertConfig,
    /// Delete Decision Manager Config
    DecisionManagerDeleteConfig,
    /// Retrieve Decision Manager Config
    DecisionManagerRetrieveConfig,
    /// Manual payment fulfillment acknowledgement
    FrmFulfillment,
    /// Get connectors feature matrix
    FeatureMatrix,
    /// Change password flow
    ChangePassword,
    /// Signout flow
    Signout,
    /// Set Dashboard Metadata flow
    SetDashboardMetadata,
    /// Get Multiple Dashboard Metadata flow
    GetMultipleDashboardMetadata,
    /// Payment Connector Verify
    VerifyPaymentConnector,
    /// Internal user signup
    InternalUserSignup,
    /// Create tenant level user
    TenantUserCreate,
    /// Switch org
    SwitchOrg,
    /// Switch merchant v2
    SwitchMerchantV2,
    /// Switch profile
    SwitchProfile,
    /// Get permission info
    GetAuthorizationInfo,
    /// Get Roles info
    GetRolesInfo,
    /// Get Parent Group Info
    GetParentGroupInfo,
    /// List roles v2
    ListRolesV2,
    /// List invitable roles at entity level
    ListInvitableRolesAtEntityLevel,
    /// List updatable roles at entity level
    ListUpdatableRolesAtEntityLevel,
    /// Get role
    GetRole,
    /// Get parent info for role
    GetRoleV2,
    /// Get role from token
    GetRoleFromToken,
    /// Get resources and groups for role from token
    GetRoleFromTokenV2,
    /// Get parent groups info for role from token
    GetParentGroupsInfoForRoleFromToken,
    /// Update user role
    UpdateUserRole,
    /// Create merchant account for user in a org
    UserMerchantAccountCreate,
    /// Create Platform
    CreatePlatformAccount,
    /// Create Org in a given tenancy
    UserOrgMerchantCreate,
    /// Generate Sample Data
    GenerateSampleData,
    /// Delete Sample Data
    DeleteSampleData,
    /// Get details of a user
    GetUserDetails,
    /// Get details of a user role in a merchant account
    GetUserRoleDetails,
    /// PaymentMethodAuth Link token create
    PmAuthLinkTokenCreate,
    /// PaymentMethodAuth Exchange token create
    PmAuthExchangeToken,
    /// Get reset password link
    ForgotPassword,
    /// Reset password using link
    ResetPassword,
    /// Force set or force change password
    RotatePassword,
    /// Invite multiple users
    InviteMultipleUser,
    /// Reinvite user
    ReInviteUser,
    /// Accept invite from email
    AcceptInviteFromEmail,
    /// Delete user role
    DeleteUserRole,
    /// Incremental Authorization flow
    PaymentsIncrementalAuthorization,
    /// Extend Authorization flow
    PaymentsExtendAuthorization,
    /// Get action URL for connector onboarding
    GetActionUrl,
    /// Sync connector onboarding status
    SyncOnboardingStatus,
    /// Reset tracking id
    ResetTrackingId,
    /// Verify email Token
    VerifyEmail,
    /// Send verify email
    VerifyEmailRequest,
    /// Update user account details
    UpdateUserAccountDetails,
    /// Accept user invitation using entities
    AcceptInvitationsV2,
    /// Accept user invitation using entities before user login
    AcceptInvitationsPreAuth,
    /// Initiate external authentication for a payment
    PaymentsExternalAuthentication,
    /// Authorize the payment after external 3ds authentication
    PaymentsAuthorize,
    /// Create Role
    CreateRole,
    /// Create Role V2
    CreateRoleV2,
    /// Update Role
    UpdateRole,
    /// User email flow start
    UserFromEmail,
    /// Begin TOTP
    TotpBegin,
    /// Reset TOTP
    TotpReset,
    /// Verify TOTP
    TotpVerify,
    /// Update TOTP secret
    TotpUpdate,
    /// Verify Access Code
    RecoveryCodeVerify,
    /// Generate or Regenerate recovery codes
    RecoveryCodesGenerate,
    /// Terminate two factor authentication
    TerminateTwoFactorAuth,
    /// Check 2FA status
    TwoFactorAuthStatus,
    /// Create user authentication method
    CreateUserAuthenticationMethod,
    /// Update user authentication method
    UpdateUserAuthenticationMethod,
    /// List user authentication methods
    ListUserAuthenticationMethods,
    /// Get user authentication method
    GetUserAuthenticationMethod,
    /// Delete user authentication method
    DeleteUserAuthenticationMethod,
    /// Get an owner's auth config by workspace name
    GetAuthConfigByOwnerName,
    /// Get an auth config by id
    GetAuthConfig,
    /// Update an auth config by id
    UpdateAuthConfig,
    /// Get sso auth url
    GetSsoAuthUrl,
    /// Signin with SSO
    SignInWithSso,
    /// Get sso auth url v2
    GetSsoAuthUrlV2,
    /// Signin with SSO v2
    SignInWithSsoV2,
    /// Auth Select
    AuthSelect,
    /// Auth Select v2
    AuthSelectV2,
    /// List Orgs for user
    ListOrgForUser,
    /// List Merchants for user in org
    ListMerchantsForUserInOrg,
    /// Get merchant account details for the user (product_type, merchant_account_type)
    GetUserMerchantDetails,
    /// List Profile for user in org and merchant
    ListProfileForUserInOrgAndMerchant,
    /// List Users in Org
    ListUsersInLineage,
    /// List invitations for user
    ListInvitationsForUser,
    /// Get theme using lineage
    GetThemeUsingLineage,
    /// Get theme using theme id
    GetThemeUsingThemeId,
    /// Upload file to theme storage
    UploadFileToThemeStorage,
    /// Create theme
    CreateTheme,
    /// Update theme
    UpdateTheme,
    /// Delete theme
    DeleteTheme,
    /// Create user theme
    CreateUserTheme,
    /// Update user theme
    UpdateUserTheme,
    /// Delete user theme
    DeleteUserTheme,
    /// Upload file to user theme storage
    UploadFileToUserThemeStorage,
    /// Get user theme using theme id
    GetUserThemeUsingThemeId,
    ///List All Themes In Lineage
    ListAllThemesInLineage,
    /// Get user theme using lineage
    GetUserThemeUsingLineage,
    /// Get user theme version
    GetUserThemeConfigVersion,
    /// List initial webhook delivery attempts
    WebhookEventInitialDeliveryAttemptList,
    /// List delivery attempts for a webhook event
    WebhookEventDeliveryAttemptList,
    /// Manually retry the delivery for a webhook event
    WebhookEventDeliveryRetry,
    /// Retrieve status of the Poll
    RetrievePollStatus,
    /// Toggles the extended card info feature in profile level
    ToggleExtendedCardInfo,
    /// Toggles the extended card info feature in profile level
    ToggleConnectorAgnosticMit,
    /// Get the extended card info associated to a payment_id
    GetExtendedCardInfo,
    /// Manually update the refund details like status, error code, error message etc.
    RefundsManualUpdate,
    /// Manually update the payment details like status, error code, error message etc.
    PaymentsManualUpdate,
    /// Manually update payment status from dashboard (Review → Succeeded/Failed, or Conflicted →
    /// one of the statuses eligible for its capture method/amounts)
    PaymentsManualStatusUpdate,
    /// List the statuses a conflicted payment is currently eligible for a manual status update to
    PaymentsManualStatusUpdateEligibleStatuses,
    #[cfg(feature = "payouts")]
    /// Manually update the payout details like status, error code, error message etc.
    PayoutsManualUpdate,
    /// Dynamic Tax Calcultion
    SessionUpdateTaxCalculation,
    ProxyConfirmIntent,
    /// Payments post session tokens flow
    PaymentsPostSessionTokens,
    /// Payments Update Metadata
    PaymentsUpdateMetadata,
    /// Payments start redirection flow
    PaymentStartRedirection,
    /// Volume split on the routing type
    VolumeSplitOnRoutingType,
    /// Report whether the Unified Connector Service kill switch has tripped a scope
    UnifiedConnectorServiceKillSwitchStatus,
    /// Clear a Unified Connector Service kill switch cutover
    UnifiedConnectorServiceKillSwitchReset,
    /// Relay flow
    Relay,
    /// Relay retrieve flow
    RelayRetrieve,
    /// Relay unreferenced refund flow
    RelayUnreferencedRefund,
    /// Card tokenization flow
    TokenizeCard,
    /// Card tokenization using payment method flow
    TokenizeCardUsingPaymentMethodId,
    /// Cards batch tokenization flow
    TokenizeCardBatch,
    /// Incoming Relay Webhook Receive
    IncomingRelayWebhookReceive,
    /// Generate Hypersense Token
    HypersenseTokenRequest,
    /// Verify Hypersense Token
    HypersenseVerifyToken,
    /// Signout Hypersense Token
    HypersenseSignoutToken,
    /// Validate a dashboard token on behalf of an external service
    ExternalServiceValidateToken,
    /// Payment Method Session Create
    PaymentMethodSessionCreate,
    /// Payment Method Session Retrieve
    PaymentMethodSessionRetrieve,
    // Payment Method Session Update
    PaymentMethodSessionUpdate,
    /// Update a saved payment method using the payment methods session
    PaymentMethodSessionUpdateSavedPaymentMethod,
    /// Delete a saved payment method using the payment methods session
    PaymentMethodSessionDeleteSavedPaymentMethod,
    /// Confirm a payment method session with payment method data
    PaymentMethodSessionConfirm,
    /// Agentic card enrollment return flow
    AgenticCardReturn,
    /// Get agentic credentials flow
    GetAgenticCredentials,
    /// Agentic instruction create flow
    AgenticInstructionCreate,
    /// Agentic instruction return flow
    AgenticInstructionReturn,
    /// Agentic instruction session retrieve flow
    AgenticInstructionSessionRetrieve,
    /// Agentic instruction cancel flow
    AgenticInstructionCancel,
    /// Create Cards Info flow
    CardsInfoCreate,
    /// Update Cards Info flow
    CardsInfoUpdate,
    /// Cards Info migrate flow
    CardsInfoMigrate,
    ///Total payment method count for merchant
    TotalPaymentMethodCount,
    /// Process Tracker Revenue Recovery Workflow Retrieve
    RevenueRecoveryRetrieve,
    /// Process Tracker Revenue Recovery Workflow Resume
    RevenueRecoveryResume,
    /// Revenue Recovery invoice cancel
    RevenueRecoveryCancel,
    /// Tokenization flow
    TokenizationCreate,
    /// Tokenization retrieve flow
    TokenizationRetrieve,
    /// Clone Connector flow
    CloneConnector,
    /// Authentication Create flow
    AuthenticationCreate,
    /// Authentication Eligibility flow
    AuthenticationEligibility,
    /// Authentication Sync flow
    AuthenticationSync,
    /// Authentication Sync Post Update flow
    AuthenticationSyncPostUpdate,
    /// Authentication Authenticate flow
    AuthenticationAuthenticate,
    /// Authentication Session Token flow
    AuthenticationSessionToken,
    /// Authentication Eligibility Check flow
    AuthenticationEligibilityCheck,
    /// Authentication Retrieve Eligibility Check flow
    AuthenticationRetrieveEligibilityCheck,
    ///Proxy Flow
    Proxy,
    /// Profile Acquirer Create flow
    ProfileAcquirerCreate,
    /// Profile Acquirer Update flow
    ProfileAcquirerUpdate,
    /// ThreeDs Decision Rule Execute flow
    ThreeDsDecisionRuleExecute,
    /// Incoming Network Token Webhook Receive
    IncomingNetworkTokenWebhookReceive,
    /// Recovery payments create flow.
    RecoveryPaymentsCreate,
    /// Tokenization delete flow
    TokenizationDelete,
    /// Payment method data backfill flow
    RecoveryDataBackfill,
    /// Revenue recovery retry stats admin migration (CSV upload)
    RecoveryRetryStatsMigration,
    /// Revenue recovery Redis operations flow
    RevenueRecoveryRedis,
    /// Payment Method balance check flow
    PaymentMethodBalanceCheck,
    /// Payments Submit Eligibility Check flow
    PaymentsSubmitCheckEligibility,
    /// Payments Submit Eligibility flow (combined eligibility + external surcharge)
    PaymentsSubmitEligibility,
    /// Apply payment method data flow
    ApplyPaymentMethodData,
    /// Payouts aggregates flow
    PayoutsAggregate,
    // Get embedded token flow
    GetEmbeddedToken,
    // Get embedded token info flow
    EmbeddedTokenInfo,
    /// Superposition SDK Config Get flow
    GetSuperpositionSdkConfig,
    /// Superposition Proxy Get Context List flow
    SuperpositionListContexts,
    /// Superposition Proxy Get Default Configs List flow
    SuperpositionListDefaultConfigs,
    /// Superposition Proxy Get Dimensions List flow
    SuperpositionListDimensions,
    /// Superposition Proxy Get Dimension flow
    SuperpositionGetDimension,
    /// Superposition Proxy Get Default Config flow
    SuperpositionGetDefaultConfig,
    /// Superposition Proxy Create Context flow
    SuperpositionCreateContext,
    /// Superposition Proxy Resolve Detailed Config flow
    SuperpositionResolveDetailedConfig,
    /// Superposition Proxy Resolve Config Explanation flow
    SuperpositionResolveConfigExplanation,
    /// Superposition Proxy List Audit Logs flow
    SuperpositionListAuditLogs,
    // Get user details internal
    GetUserDetailsInternal,
    // List users internal
    ListUsersInternal,
    // List members for entity
    ListMembersForEntity,
    /// Authorize external token
    AuthorizeUserToken,
    /// Generic pay inbound charge flow, for any provider
    TelephoneOrderCharge,
}

/// Trait for providing generic behaviour to flow metric
pub trait FlowMetric: ToString + std::fmt::Debug + Clone {}
impl FlowMetric for Flow {}

/// Category of log event.
#[derive(Debug)]
pub enum Category {
    /// Redis: general.
    Redis,
    /// API: general.
    Api,
    /// Database: general.
    Store,
    /// Event: general.
    Event,
    /// General: general.
    General,
}
