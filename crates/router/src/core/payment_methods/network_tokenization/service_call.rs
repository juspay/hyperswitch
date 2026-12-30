//! A call to the network tokenization service, modelled as a type-state machine:
//! [`Init`] -> [`Credentialed`] -> [`Prepared`] -> [`Received`].
//!
//! A request can only be prepared once credentials are resolved, so a call without credentials
//! does not compile.

use api_models::admin as admin_api;
use common_utils::{
    errors::CustomResult,
    ext_traits::{BytesExt, ValueExt},
    request::RequestContent,
};
use error_stack::{report, Report, ResultExt};
use hyperswitch_interfaces::consts::USER_AGENT;
use hyperswitch_masking::{ExposeInterface, Mask, PeekInterface, Secret};
use serde::de::DeserializeOwned;

use crate::{
    core::errors::NetworkTokenizationError,
    headers, logger,
    routes::SessionState,
    services, settings,
    types::{domain, payment_methods as pm_types, Response},
};

// Names under which the operations appear in logs.
const GENERATE_TOKEN_TAG: &str = "generate_token";
const FETCH_TOKEN_TAG: &str = "get_network_token";
const CHECK_TOKEN_STATUS_TAG: &str = "check_token_status";
#[cfg(feature = "v1")]
const DELETE_TOKEN_TAG: &str = "delete_network_token";
#[cfg(feature = "v2")]
const CHECK_ELIGIBILITY_TAG: &str = "fetch_nt_eligibility";

/// Where the credentials for a call come from.
pub trait CredentialSource {
    fn get_credentials(
        &self,
        service: &settings::NetworkTokenizationService,
    ) -> CustomResult<admin_api::InternalNetworkTokenizationCredentials, NetworkTokenizationError>;
}

/// What is saved for network tokenization on the merchant account, if anything.
fn get_saved_credentials(
    merchant_account: &domain::MerchantAccount,
) -> CustomResult<Option<admin_api::NetworkTokeizationProviderCredentials>, NetworkTokenizationError>
{
    merchant_account
        .network_tokenization_credentials
        .clone()
        .map(|credentials| {
            credentials
                .into_inner()
                .expose()
                .parse_value::<admin_api::NetworkTokeizationProviderCredentials>(
                    "NetworkTokeizationProviderCredentials",
                )
                .change_context(NetworkTokenizationError::MerchantCredentialsInvalid)
                .attach_printable_lazy(|| {
                    format!(
                        "merchant_id: {}",
                        merchant_account.get_id().get_string_repr()
                    )
                })
        })
        .transpose()
}

/// A merchant uses its own credentials, and those of the service configuration when it has none.
impl CredentialSource for domain::MerchantAccount {
    fn get_credentials(
        &self,
        service: &settings::NetworkTokenizationService,
    ) -> CustomResult<admin_api::InternalNetworkTokenizationCredentials, NetworkTokenizationError>
    {
        match get_saved_credentials(self)? {
            Some(
                admin_api::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(
                    credentials,
                ),
            ) => Ok(credentials),
            // The credentials of its platform merchant are used, never those of the service
            // configuration.
            Some(admin_api::NetworkTokeizationProviderCredentials::SubMerchantId(_)) => Err(
                report!(NetworkTokenizationError::SubMerchantHasNoCredentials),
            ),
            None => Ok(admin_api::InternalNetworkTokenizationCredentials {
                token_service_api_key: service.token_service_api_key.clone(),
                public_key: service.public_key.clone(),
                private_key: service.private_key.clone(),
                key_id: Secret::new(service.key_id.clone()),
                token_service_merchant_id: service.token_service_merchant_id.clone(),
            }),
        }
    }
}

/// The sub-merchant under which a network token is created for the merchant that takes the
/// payment, when it is a sub-merchant of the merchant whose credentials are used.
pub fn get_sub_merchant_id(
    merchant_account: &domain::MerchantAccount,
) -> CustomResult<Option<String>, NetworkTokenizationError> {
    Ok(match get_saved_credentials(merchant_account)? {
        Some(admin_api::NetworkTokeizationProviderCredentials::SubMerchantId(sub_merchant_id)) => {
            Some(sub_merchant_id)
        }
        Some(admin_api::NetworkTokeizationProviderCredentials::InternalNetworkTokenService(_))
        | None => None,
    })
}

/// The operations offered by the tokenization service.
#[derive(Debug)]
pub enum Operation {
    GenerateToken,
    FetchToken {
        timeout_in_secs: Option<u64>,
    },
    CheckTokenStatus,
    #[cfg(feature = "v1")]
    DeleteToken,
    #[cfg(feature = "v2")]
    CheckEligibility {
        card_bin: String,
    },
}

impl Operation {
    fn method(&self) -> services::Method {
        match self {
            Self::GenerateToken | Self::FetchToken { .. } | Self::CheckTokenStatus => {
                services::Method::Post
            }
            #[cfg(feature = "v1")]
            Self::DeleteToken => services::Method::Post,
            #[cfg(feature = "v2")]
            Self::CheckEligibility { .. } => services::Method::Get,
        }
    }

    fn url(&self, endpoints: &settings::NetworkTokenizationService) -> String {
        match self {
            Self::GenerateToken => endpoints.generate_token_url.to_string(),
            Self::FetchToken { .. } => endpoints.fetch_token_url.to_string(),
            Self::CheckTokenStatus => endpoints.check_token_status_url.to_string(),
            #[cfg(feature = "v1")]
            Self::DeleteToken => endpoints.delete_token_url.to_string(),
            #[cfg(feature = "v2")]
            Self::CheckEligibility { card_bin } => format!(
                "{}/{card_bin}?options.check_tokenize_support=true",
                endpoints.check_tokenize_eligibility_url
            ),
        }
    }

    fn tag(&self) -> &'static str {
        match self {
            Self::GenerateToken => GENERATE_TOKEN_TAG,
            Self::FetchToken { .. } => FETCH_TOKEN_TAG,
            Self::CheckTokenStatus => CHECK_TOKEN_STATUS_TAG,
            #[cfg(feature = "v1")]
            Self::DeleteToken => DELETE_TOKEN_TAG,
            #[cfg(feature = "v2")]
            Self::CheckEligibility { .. } => CHECK_ELIGIBILITY_TAG,
        }
    }

    fn timeout_in_secs(&self) -> Option<u64> {
        match self {
            Self::FetchToken { timeout_in_secs } => *timeout_in_secs,
            Self::GenerateToken | Self::CheckTokenStatus => None,
            #[cfg(feature = "v1")]
            Self::DeleteToken => None,
            #[cfg(feature = "v2")]
            Self::CheckEligibility { .. } => None,
        }
    }

    /// The error reported when the service refuses this operation.
    fn failure(&self) -> NetworkTokenizationError {
        match self {
            Self::GenerateToken => NetworkTokenizationError::NetworkTokenizationFailed,
            Self::FetchToken { .. } | Self::CheckTokenStatus => {
                NetworkTokenizationError::FetchNetworkTokenFailed
            }
            #[cfg(feature = "v1")]
            Self::DeleteToken => NetworkTokenizationError::DeleteNetworkTokenFailed,
            #[cfg(feature = "v2")]
            Self::CheckEligibility { .. } => NetworkTokenizationError::ApiError,
        }
    }
}

/// A call to the tokenization service in state `S`.
pub struct TokenizationServiceCall<'a, S> {
    state: &'a SessionState,
    call_state: S,
}

/// No credentials resolved yet.
pub struct Init;

/// The credentials the call will be made with are known.
pub struct Credentialed<'a> {
    endpoints: &'a settings::NetworkTokenizationService,
    credentials: admin_api::InternalNetworkTokenizationCredentials,
}

/// The request is complete and ready to be sent.
pub struct Prepared {
    request: services::Request,
    operation: Operation,
}

/// The service accepted the request and returned this response.
pub struct Received {
    response: Response,
}

impl<'a> TokenizationServiceCall<'a, Init> {
    pub fn new(state: &'a SessionState) -> Self {
        Self {
            state,
            call_state: Init,
        }
    }

    pub fn with_credentials_from(
        self,
        source: &impl CredentialSource,
    ) -> CustomResult<TokenizationServiceCall<'a, Credentialed<'a>>, NetworkTokenizationError> {
        let endpoints = self
            .state
            .conf
            .network_tokenization_service
            .as_ref()
            .ok_or(NetworkTokenizationError::NetworkTokenizationServiceNotConfigured)?
            .get_inner();

        Ok(TokenizationServiceCall {
            state: self.state,
            call_state: Credentialed {
                endpoints,
                credentials: source.get_credentials(endpoints)?,
            },
        })
    }
}

impl<'a> TokenizationServiceCall<'a, Credentialed<'a>> {
    /// The keys used to encrypt the request payload and decrypt the response payload.
    pub fn credentials(&self) -> &admin_api::InternalNetworkTokenizationCredentials {
        &self.call_state.credentials
    }

    pub fn prepare(
        self,
        operation: Operation,
        body: Option<RequestContent>,
    ) -> TokenizationServiceCall<'a, Prepared> {
        let Credentialed {
            endpoints,
            credentials,
        } = self.call_state;

        let mut request = services::Request::new(operation.method(), &operation.url(endpoints));
        request.add_header(
            headers::CONTENT_TYPE,
            mime::APPLICATION_JSON.essence_str().into(),
        );
        request.add_header(
            headers::AUTHORIZATION,
            credentials
                .token_service_api_key
                .peek()
                .clone()
                .into_masked(),
        );
        request.add_header(headers::USER_AGENT, USER_AGENT.to_string().into());
        if let Some(merchant_id) = credentials.token_service_merchant_id {
            request.add_header(headers::X_MERCHANT_ID, merchant_id.into());
        }
        request.add_default_headers();

        if let Some(body_content) = body {
            request.set_body(body_content);
        }

        TokenizationServiceCall {
            state: self.state,
            call_state: Prepared { request, operation },
        }
    }
}

impl<'a> TokenizationServiceCall<'a, Prepared> {
    pub async fn send(
        self,
    ) -> CustomResult<TokenizationServiceCall<'a, Received>, NetworkTokenizationError> {
        let Prepared { request, operation } = self.call_state;

        logger::info!(
            "Network token service request [{}]: {:?}",
            operation.tag(),
            request
        );

        let response = services::call_connector_api(
            self.state,
            request,
            operation.tag(),
            operation.timeout_in_secs(),
        )
        .await
        .change_context(NetworkTokenizationError::ApiError)?
        .map_err(|error_response| report_error_response(&operation, &error_response))?;

        Ok(TokenizationServiceCall {
            state: self.state,
            call_state: Received { response },
        })
    }
}

impl TokenizationServiceCall<'_, Received> {
    pub fn parse<T: DeserializeOwned>(self) -> CustomResult<T, NetworkTokenizationError> {
        self.call_state
            .response
            .response
            .parse_struct(std::any::type_name::<T>())
            .change_context(NetworkTokenizationError::ResponseDeserializationFailed)
    }
}

/// Reports only the known fields of an error response. The raw body and headers are not masked,
/// so they must not reach the logs.
fn report_error_response(
    operation: &Operation,
    error_response: &Response,
) -> Report<NetworkTokenizationError> {
    let parsed_error: CustomResult<pm_types::NetworkTokenErrorResponse, _> = error_response
        .response
        .parse_struct("NetworkTokenErrorResponse");

    match parsed_error {
        Ok(error) => {
            logger::error!(
                operation = operation.tag(),
                status_code = error_response.status_code,
                error_code = %error.error_info.code,
                request_id = ?error.error_info.request_id,
                user_message = ?error.error_info.user_message,
                developer_message = ?error.error_info.developer_message,
                "Network tokenization error: {:?}",
                error.error_message
            );
            report!(operation.failure()).attach_printable(format!(
                "{} failed with status code {} and error code {}: {}",
                operation.tag(),
                error_response.status_code,
                error.error_info.code,
                error
                    .error_message
                    .as_deref()
                    .unwrap_or("Unknown provider error")
            ))
        }
        Err(error) => error
            .change_context(NetworkTokenizationError::ResponseDeserializationFailed)
            .attach_printable(format!(
                "{} failed with status code {}",
                operation.tag(),
                error_response.status_code
            )),
    }
}
