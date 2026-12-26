pub mod customers_error_response;
pub mod error_handlers;
#[cfg(feature = "olap")]
pub mod launch_sage;
#[cfg(feature = "olap")]
pub mod oidc;
pub mod transformers;
#[cfg(feature = "olap")]
pub mod user;
pub mod utils;

use std::fmt::Display;

pub use ::payment_methods::core::errors::VaultError;
use actix_web::{body::BoxBody, ResponseError};
pub use common_utils::errors::{CustomResult, ParsingError, ValidationError};
use diesel_models::errors as storage_errors;
pub use hyperswitch_domain_models::errors::api_error_response::{
    ApiErrorResponse, ErrorType, NotImplementedMessage,
};
pub use hyperswitch_interfaces::errors::ConnectorError;
pub use redis_interface::errors::RedisError;
use scheduler::errors as sch_errors;
use storage_impl::errors as storage_impl_errors;
#[cfg(feature = "olap")]
pub use user::*;

pub use self::{
    customers_error_response::CustomersErrorResponse,
    sch_errors::*,
    storage_errors::*,
    storage_impl_errors::*,
    utils::{ConnectorErrorExt, StorageErrorExt},
};
use crate::services;
pub type RouterResult<T> = CustomResult<T, ApiErrorResponse>;
pub type RouterResponse<T> = CustomResult<services::ApplicationResponse<T>, ApiErrorResponse>;

pub type ApplicationResult<T> = error_stack::Result<T, ApplicationError>;
pub type ApplicationResponse<T> = ApplicationResult<services::ApplicationResponse<T>>;

pub type CustomerResponse<T> =
    CustomResult<services::ApplicationResponse<T>, CustomersErrorResponse>;

macro_rules! impl_error_display {
    ($st: ident, $arg: tt) => {
        impl Display for $st {
            fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(
                    fmt,
                    "{{ error_type: {:?}, error_description: {} }}",
                    self, $arg
                )
            }
        }
    };
}

#[macro_export]
macro_rules! capture_method_not_supported {
    ($connector:expr, $capture_method:expr) => {
        Err(errors::ConnectorError::NotSupported {
            message: format!("{} for selected payment method", $capture_method),
            connector: $connector,
        }
        .into())
    };
    ($connector:expr, $capture_method:expr, $payment_method_type:expr) => {
        Err(errors::ConnectorError::NotSupported {
            message: format!("{} for {}", $capture_method, $payment_method_type),
            connector: $connector,
        }
        .into())
    };
}

#[macro_export]
macro_rules! unimplemented_payment_method {
    ($payment_method:expr, $connector:expr) => {
        errors::ConnectorError::NotImplemented(format!(
            "{} through {}",
            $payment_method, $connector
        ))
    };
    ($payment_method:expr, $flow:expr, $connector:expr) => {
        errors::ConnectorError::NotImplemented(format!(
            "{} {} through {}",
            $payment_method, $flow, $connector
        ))
    };
}

macro_rules! impl_error_type {
    ($name: ident, $arg: tt) => {
        // Serializable so `ResultCodec` can replay a recorded failure as itself.
        #[derive(Debug, serde::Serialize, serde::Deserialize)]
        pub struct $name;

        impl_error_display!($name, $arg);

        impl std::error::Error for $name {}
    };
}

impl_error_type!(EncryptionError, "Encryption error");

impl From<ring::error::Unspecified> for EncryptionError {
    fn from(_: ring::error::Unspecified) -> Self {
        Self
    }
}

pub fn http_not_implemented() -> actix_web::HttpResponse<BoxBody> {
    ApiErrorResponse::NotImplemented {
        message: NotImplementedMessage::Default,
    }
    .error_response()
}

#[derive(Debug, thiserror::Error)]
pub enum HealthCheckOutGoing {
    #[error("Outgoing call failed with error: {message}")]
    OutGoingFailed { message: String },
}

#[derive(Debug, thiserror::Error, serde::Serialize)]
pub enum WebhooksFlowError {
    #[error("Merchant webhook config not found")]
    MerchantConfigNotFound,
    #[error("Webhook details for merchant not configured")]
    MerchantWebhookDetailsNotFound,
    #[error("Merchant does not have a webhook URL configured")]
    MerchantWebhookUrlNotConfigured,
    #[error("Webhook event updation failed")]
    WebhookEventUpdationFailed,
    #[error("Outgoing webhook body signing failed")]
    OutgoingWebhookSigningFailed,
    #[error("Webhook api call to merchant failed")]
    CallToMerchantFailed,
    #[error("Webhook not received by merchant")]
    NotReceivedByMerchant,
    #[error("Webhook not received by recipient")]
    NotReceivedByRecipient,
    #[error("Dispute webhook status validation failed")]
    DisputeWebhookValidationFailed,
    #[error("Outgoing webhook body encoding failed")]
    OutgoingWebhookEncodingFailed,
    #[error("Failed to update outgoing webhook process tracker task")]
    OutgoingWebhookProcessTrackerTaskUpdateFailed,
    #[error("Failed to schedule retry attempt for outgoing webhook")]
    OutgoingWebhookRetrySchedulingFailed,
    #[error("Outgoing webhook response encoding failed")]
    OutgoingWebhookResponseEncodingFailed,
    #[error("ID generation failed")]
    IdGenerationFailed,
    #[error("Webhook API call failed")]
    WebhookCallFailed,
    #[error("Webhook request construction failed")]
    WebhookRequestConstructionFailed,
}

impl WebhooksFlowError {
    pub(crate) fn is_webhook_delivery_retryable_error(&self) -> bool {
        match self {
            Self::MerchantConfigNotFound
            | Self::MerchantWebhookDetailsNotFound
            | Self::MerchantWebhookUrlNotConfigured
            | Self::OutgoingWebhookResponseEncodingFailed
            | Self::WebhookRequestConstructionFailed => false,

            Self::WebhookEventUpdationFailed
            | Self::OutgoingWebhookSigningFailed
            | Self::CallToMerchantFailed
            | Self::NotReceivedByMerchant
            | Self::DisputeWebhookValidationFailed
            | Self::OutgoingWebhookEncodingFailed
            | Self::OutgoingWebhookProcessTrackerTaskUpdateFailed
            | Self::OutgoingWebhookRetrySchedulingFailed
            | Self::IdGenerationFailed
            | Self::WebhookCallFailed
            | Self::NotReceivedByRecipient => true,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApplePayDecryptionError {
    #[error("Failed to base64 decode input data")]
    Base64DecodingFailed,
    #[error("Failed to decrypt input data")]
    DecryptionFailed,
    #[error("Certificate parsing failed")]
    CertificateParsingFailed,
    #[error("Certificate parsing failed")]
    MissingMerchantId,
    #[error("Key Deserialization failure")]
    KeyDeserializationFailed,
    #[error("Failed to Derive a shared secret key")]
    DerivingSharedSecretKeyFailed,
}

#[derive(Debug, thiserror::Error)]
pub enum PazeDecryptionError {
    #[error("Failed to base64 decode input data")]
    Base64DecodingFailed,
    #[error("Failed to decrypt input data")]
    DecryptionFailed,
    #[error("Certificate parsing failed")]
    CertificateParsingFailed,
}

#[derive(Debug, thiserror::Error)]
pub enum GooglePayDecryptionError {
    #[error("Invalid expiration time")]
    InvalidExpirationTime,
    #[error("Failed to base64 decode input data")]
    Base64DecodingFailed,
    #[error("Failed to decrypt input data")]
    DecryptionFailed,
    #[error("Failed to deserialize input data")]
    DeserializationFailed,
    #[error("Certificate parsing failed")]
    CertificateParsingFailed,
    #[error("Key deserialization failure")]
    KeyDeserializationFailed,
    #[error("Failed to derive a shared ephemeral key")]
    DerivingSharedEphemeralKeyFailed,
    #[error("Failed to derive a shared secret key")]
    DerivingSharedSecretKeyFailed,
    #[error("Failed to parse the tag")]
    ParsingTagError,
    #[error("HMAC verification failed")]
    HmacVerificationFailed,
    #[error("Failed to derive Elliptic Curve key")]
    DerivingEcKeyFailed,
    #[error("Failed to Derive Public key")]
    DerivingPublicKeyFailed,
    #[error("Failed to Derive Elliptic Curve group")]
    DerivingEcGroupFailed,
    #[error("Failed to allocate memory for big number")]
    BigNumAllocationFailed,
    #[error("Failed to get the ECDSA signature")]
    EcdsaSignatureFailed,
    #[error("Failed to verify the signature")]
    SignatureVerificationFailed,
    #[error("Invalid signature is provided")]
    InvalidSignature,
    #[error("Failed to parse the Signed Key")]
    SignedKeyParsingFailure,
    #[error("The Signed Key is expired")]
    SignedKeyExpired,
    #[error("Failed to parse the ECDSA signature")]
    EcdsaSignatureParsingFailed,
    #[error("Invalid intermediate signature is provided")]
    InvalidIntermediateSignature,
    #[error("Invalid protocol version")]
    InvalidProtocolVersion,
    #[error("Decrypted Token has expired")]
    DecryptedTokenExpired,
    #[error("Failed to parse the given value")]
    ParsingFailed,
    #[error("Gateway merchant id in the token does not match the merchant being paid")]
    InvalidGatewayMerchantId,
}

// Serializable under `deja` so a recorded error replays as the same variant.
#[derive(Debug, Clone, thiserror::Error)]
#[cfg_attr(feature = "deja", derive(serde::Serialize, serde::Deserialize))]
pub enum RoutingError {
    #[error("Merchant routing algorithm not found in cache")]
    CacheMiss,
    #[error("Final connector selection failed")]
    ConnectorSelectionFailed,
    #[error("[DSL] Missing required field in payment data: '{field_name}'")]
    DslMissingRequiredField { field_name: String },
    #[error("The lock on the DSL cache is most probably poisoned")]
    DslCachePoisoned,
    #[error("Expected DSL to be saved in DB but did not find")]
    DslMissingInDb,
    #[error("Unable to parse DSL from JSON")]
    DslParsingError,
    #[error("Failed to initialize DSL backend")]
    DslBackendInitError,
    #[error("Error updating merchant with latest dsl cache contents")]
    DslMerchantUpdateError,
    #[error("Error executing the DSL")]
    DslExecutionError,
    #[error("Final connector selection failed")]
    DslFinalConnectorSelectionFailed,
    #[error("[DSL] Received incorrect selection algorithm as DSL output")]
    DslIncorrectSelectionAlgorithm,
    #[error("there was an error saving/retrieving values from the kgraph cache")]
    KgraphCacheFailure,
    #[error("failed to refresh the kgraph cache")]
    KgraphCacheRefreshFailed,
    #[error("failed to fetch merchant connector accounts")]
    MerchantConnectorAccountsFetchFailed,
    #[error("there was an error during the kgraph analysis phase")]
    KgraphAnalysisError,
    #[error("'profile_id' was not provided")]
    ProfileIdMissing,
    #[error("the profile was not found in the database")]
    ProfileNotFound,
    #[error("failed to fetch the fallback config for the merchant")]
    FallbackConfigFetchFailed,
    #[error("Invalid connector name received: '{0}'")]
    InvalidConnectorName(String),
    #[error("The routing algorithm in merchant account had invalid structure")]
    InvalidRoutingAlgorithmStructure,
    #[error("Volume split failed")]
    VolumeSplitFailed,
    #[error("Unable to parse metadata")]
    MetadataParsingError,
    #[error("Unable to retrieve success based routing config")]
    SuccessBasedRoutingConfigError,
    #[error("Params not found in success based routing config")]
    SuccessBasedRoutingParamsNotFoundError,
    #[error("Unable to calculate success based routing config from dynamic routing service")]
    SuccessRateCalculationError,
    #[error("Success rate client from dynamic routing gRPC service not initialized")]
    SuccessRateClientInitializationError,
    #[error("Elimination client from dynamic routing gRPC service not initialized")]
    EliminationClientInitializationError,
    #[error("Unable to analyze elimination routing config from dynamic routing service")]
    EliminationRoutingCalculationError,
    #[error("Params not found in elimination based routing config")]
    EliminationBasedRoutingParamsNotFoundError,
    #[error("Unable to retrieve elimination based routing config")]
    EliminationRoutingConfigError,
    #[error(
        "Invalid elimination based connector label received from dynamic routing service: '{0}'"
    )]
    InvalidEliminationBasedConnectorLabel(String),
    #[error("Unable to convert from '{from}' to '{to}'")]
    GenericConversionError { from: String, to: String },
    #[error("Invalid success based connector label received from dynamic routing service: '{0}'")]
    InvalidSuccessBasedConnectorLabel(String),
    #[error("unable to find '{field}'")]
    GenericNotFoundError { field: String },
    #[error("Unable to deserialize from '{from}' to '{to}'")]
    DeserializationError { from: String, to: String },
    #[error("Unable to retrieve contract based routing config")]
    ContractBasedRoutingConfigError,
    #[error("Params not found in contract based routing config")]
    ContractBasedRoutingParamsNotFoundError,
    #[error("Unable to calculate contract score from dynamic routing service: '{err}'")]
    ContractScoreCalculationError { err: String },
    #[error("Unable to update contract score on dynamic routing service")]
    ContractScoreUpdationError,
    #[error("contract routing client from dynamic routing gRPC service not initialized")]
    ContractRoutingClientInitializationError,
    #[error("Invalid contract based connector label received from dynamic routing service: '{0}'")]
    InvalidContractBasedConnectorLabel(String),
    #[error("Failed to perform routing in open_router")]
    OpenRouterCallFailed,
    #[error("Error from open_router: {0}")]
    OpenRouterError(String),
    #[error("Decision engine responded with validation error: {0}")]
    DecisionEngineValidationError(String),
    #[error("Invalid transaction type")]
    InvalidTransactionType,
    #[error("Routing events error: {message}, status code: {status_code}")]
    RoutingEventsError { message: String, status_code: u16 },
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ConditionalConfigError {
    #[error("failed to fetch the fallback config for the merchant")]
    FallbackConfigFetchFailed,
    #[error("The lock on the DSL cache is most probably poisoned")]
    DslCachePoisoned,
    #[error("Merchant routing algorithm not found in cache")]
    CacheMiss,
    #[error("Expected DSL to be saved in DB but did not find")]
    DslMissingInDb,
    #[error("Unable to parse DSL from JSON")]
    DslParsingError,
    #[error("Failed to initialize DSL backend")]
    DslBackendInitError,
    #[error("Error executing the DSL")]
    DslExecutionError,
    #[error("Error constructing the Input")]
    InputConstructionError,
}

#[derive(Debug, thiserror::Error)]
pub enum NetworkTokenizationError {
    #[error("Network tokenization failed")]
    NetworkTokenizationFailed,
    #[error("Failed to save network token in vault")]
    SaveNetworkTokenFailed,
    #[error("Failed to fetch network token details from vault")]
    FetchNetworkTokenFailed,
    #[error("Failed to encode network token vault request")]
    RequestEncodingFailed,
    #[error("Failed to deserialize network token service response")]
    ResponseDeserializationFailed,
    #[error("Failed to delete network token")]
    DeleteNetworkTokenFailed,
    #[error("Network token service not configured")]
    NetworkTokenizationServiceNotConfigured,
    #[error("Failed while calling Network Token Service API")]
    ApiError,
    #[error("Network Tokenization is not enabled for profile")]
    NetworkTokenizationNotEnabledForProfile,
    #[error("Network Tokenization is not supported for {message}")]
    NotSupported { message: String },
    #[error("Failed to encrypt the NetworkToken payment method details")]
    NetworkTokenDetailsEncryptionFailed,
    #[error("Failed to fetch Alt-ID from network token service")]
    FetchAltIdFailed,
    #[error("Failed to encrypt card data")]
    CardDataEncryptionFailed,
    #[error("Failed to decrypt response data")]
    ResponseDecryptionFailed,
}

#[derive(Debug, thiserror::Error)]
pub enum AgenticTokenizationError {
    #[error("Failed while calling Agentic Tokenization API")]
    ApiError,
    #[error("Failed to encode agentic tokenization request")]
    RequestEncodingFailed,
    #[error("Failed to deserialize agentic tokenization response")]
    ResponseDeserializationFailed,
    #[error("Agentic tokenization request refused: {code}: {message}")]
    RequestRefused { code: String, message: String },
}

impl AgenticTokenizationError {
    /// Whether the service refused the request with this error code
    pub fn is_refused(&self, error_code: &str) -> bool {
        match self {
            Self::RequestRefused { code, .. } => code == error_code,
            Self::ApiError | Self::RequestEncodingFailed | Self::ResponseDeserializationFailed => {
                false
            }
        }
    }
}

impl common_utils::errors::ErrorSwitch<ApiErrorResponse> for AgenticTokenizationError {
    fn switch(&self) -> ApiErrorResponse {
        match self {
            Self::RequestRefused { code, message } => ApiErrorResponse::UnprocessableEntity {
                message: format!("{code}: {message}"),
            },
            Self::ApiError | Self::RequestEncodingFailed | Self::ResponseDeserializationFailed => {
                ApiErrorResponse::InternalServerError
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BulkNetworkTokenizationError {
    #[error("Failed to validate card details")]
    CardValidationFailed,
    #[error("Failed to validate payment method details")]
    PaymentMethodValidationFailed,
    #[error("Failed to assign a customer to the card")]
    CustomerAssignmentFailed,
    #[error("Failed to perform BIN lookup for the card")]
    BinLookupFailed,
    #[error("Failed to tokenize the card details with the network")]
    NetworkTokenizationFailed,
    #[error("Failed to store the card details in locker")]
    VaultSaveFailed,
    #[error("Failed to create a payment method entry")]
    PaymentMethodCreationFailed,
    #[error("Failed to update the payment method")]
    PaymentMethodUpdationFailed,
}

#[cfg(all(feature = "revenue_recovery", feature = "v2"))]
#[derive(Debug, thiserror::Error)]
pub enum RevenueRecoveryError {
    #[error("Failed to fetch payment intent")]
    PaymentIntentFetchFailed,
    #[error("Failed to fetch payment attempt")]
    PaymentAttemptFetchFailed,
    #[error("Failed to fetch payment attempt")]
    PaymentAttemptIdNotFound,
    #[error("Failed to get revenue recovery invoice webhook")]
    InvoiceWebhookProcessingFailed,
    #[error("Failed to get revenue recovery invoice transaction")]
    TransactionWebhookProcessingFailed,
    #[error("Failed to create payment intent")]
    PaymentIntentCreateFailed,
    #[error("Failed to update payment intent")]
    PaymentIntentUpdateFailed,
    #[error("Source verification failed for billing connector")]
    WebhookAuthenticationFailed,
    #[error("Payment merchant connector account {id} not found using account reference id")]
    PaymentMerchantConnectorAccountNotFound { id: String },
    #[error("Payment attempt cannot be recorded while the invoice is in {status} state")]
    PaymentAttemptRecordNotAllowed { status: String },
    #[error("The transaction is already recorded against the invoice")]
    PaymentAttemptAlreadyRecorded,
    #[error("Failed to fetch primitive date_time")]
    ScheduleTimeFetchFailed,
    #[error("Failed to create process tracker")]
    ProcessTrackerCreationError,
    #[error("Failed to get the response from process tracker")]
    ProcessTrackerResponseError,
    #[error("Billing connector psync call failed")]
    BillingConnectorPaymentsSyncFailed,
    #[error("Billing connector invoice sync call failed")]
    BillingConnectorInvoiceSyncFailed,
    #[error("Failed to fetch connector customer ID")]
    CustomerIdNotFound,
    #[error("Failed to get the billing threshold retry count")]
    BillingThresholdRetryCountFetchFailed,
    #[error("Failed to get the grace period days")]
    GracePeriodDaysFetchFailed,
    #[error("Failed to get the retry algorithm type")]
    RetryAlgorithmTypeNotFound,
    #[error("Failed to update the retry algorithm type")]
    RetryAlgorithmUpdationFailed,
    #[error("Failed to create the revenue recovery attempt data")]
    RevenueRecoveryAttemptDataCreateFailed,
    #[error("Failed to insert the revenue recovery payment method data in redis")]
    RevenueRecoveryRedisInsertFailed,
}

#[cfg(all(feature = "revenue_recovery", feature = "v2"))]
impl common_utils::errors::ErrorSwitch<ApiErrorResponse> for RevenueRecoveryError {
    fn switch(&self) -> ApiErrorResponse {
        match self {
            Self::WebhookAuthenticationFailed => ApiErrorResponse::WebhookAuthenticationFailed,
            Self::InvoiceWebhookProcessingFailed
            | Self::TransactionWebhookProcessingFailed
            | Self::RevenueRecoveryAttemptDataCreateFailed
            | Self::CustomerIdNotFound => ApiErrorResponse::WebhookUnprocessableEntity,

            Self::PaymentMerchantConnectorAccountNotFound { id } => {
                ApiErrorResponse::MerchantConnectorAccountNotFound { id: id.clone() }
            }
            Self::PaymentAttemptRecordNotAllowed { status } => {
                ApiErrorResponse::PreconditionFailed {
                    message: format!(
                        "payment attempt cannot be recorded because the invoice is already in \
                         {status} state"
                    ),
                }
            }

            Self::PaymentAttemptAlreadyRecorded => ApiErrorResponse::GenericDuplicateError {
                message: "The transaction is already recorded against this invoice".to_string(),
            },

            Self::BillingThresholdRetryCountFetchFailed => {
                ApiErrorResponse::InvalidConnectorConfiguration {
                    config: "revenue_recovery.billing_connector_retry_threshold".to_string(),
                }
            }
            Self::GracePeriodDaysFetchFailed => ApiErrorResponse::InvalidConnectorConfiguration {
                config: "revenue_recovery.grace_period_days".to_string(),
            },

            Self::PaymentAttemptIdNotFound | Self::RetryAlgorithmTypeNotFound => {
                ApiErrorResponse::WebhookResourceNotFound
            }
            Self::PaymentIntentUpdateFailed
            | Self::PaymentIntentFetchFailed
            | Self::PaymentAttemptFetchFailed
            | Self::PaymentIntentCreateFailed
            | Self::ScheduleTimeFetchFailed
            | Self::ProcessTrackerCreationError
            | Self::ProcessTrackerResponseError
            | Self::BillingConnectorPaymentsSyncFailed
            | Self::BillingConnectorInvoiceSyncFailed
            | Self::RetryAlgorithmUpdationFailed
            | Self::RevenueRecoveryRedisInsertFailed => ApiErrorResponse::WebhookProcessingFailure,
        }
    }
}
