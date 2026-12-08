//! Authentication.
//!
//! Modelled on the router's `AuthenticateAndFetch`: a route names the authentication it wants, as
//! a **required argument** to [`crate::services::server_wrap`]. That is the load-bearing property
//! — a route added later cannot silently skip authentication, because omitting the argument is a
//! compile error. [`NoAuth`] exists so that "this route is deliberately open" is a decision
//! someone wrote down and a reviewer can grep for.
//!
//! Unlike the router's trait, ours yields `()`. The router's returns a merchant context the
//! handler goes on to use — which is why it cannot be middleware. Ours has nothing to hand back,
//! and gains a type parameter the day it does. Like the router's, it is async, because a check
//! may have to ask another service: [`JwtAuth`] asks the router.

use actix_web::http::header::{HeaderMap, AUTHORIZATION};
use error_stack::report;
use hyperswitch_masking::{PeekInterface, Secret};

use crate::{errors::ObservabilityError, state::AppState};

/// Extract a Bearer JWT following Router's header helper pattern, without inspecting its claims.
/// Reject duplicate credentials; never attach the header value to an error report.
pub fn get_jwt_from_authorization_header(
    headers: &HeaderMap,
) -> error_stack::Result<Secret<String>, ObservabilityError> {
    let mut values = headers.get_all(AUTHORIZATION);
    let value = values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| report!(ObservabilityError::InvalidSession))?;
    if values.next().is_some() {
        return Err(report!(ObservabilityError::InvalidSession));
    }
    Ok(Secret::new(value.to_owned()))
}

/// The header carrying the internal API key.
///
/// Spelled to match the rest of the repo (`router/src/lib.rs`, `subscriptions/src/helpers.rs`),
/// which each declare their own copy. It says "service-to-service" where the router's `api-key`
/// says "merchant credential", and this is the former.
pub const X_INTERNAL_API_KEY: &str = "X-Internal-Api-Key";

/// A way of authenticating a request.
///
/// `Sync` because implementations are passed as `&dyn Authenticate` into an async wrapper.
#[async_trait::async_trait]
pub trait Authenticate: Sync {
    /// Authenticate a request, or reject it.
    async fn authenticate(
        &self,
        request_headers: &HeaderMap,
        state: &AppState,
    ) -> error_stack::Result<(), ObservabilityError>;
}

/// Requires a valid internal API key in the [`X_INTERNAL_API_KEY`] header.
#[derive(Debug, Default)]
pub struct InternalApiKeyAuth;

#[async_trait::async_trait]
impl Authenticate for InternalApiKeyAuth {
    async fn authenticate(
        &self,
        request_headers: &HeaderMap,
        state: &AppState,
    ) -> error_stack::Result<(), ObservabilityError> {
        let supplied_key = request_headers
            .get(X_INTERNAL_API_KEY)
            .ok_or_else(|| {
                report!(ObservabilityError::Unauthorized)
                    .attach_printable("Internal API key header not present")
            })?
            .to_str()
            .map_err(|_| {
                report!(ObservabilityError::Unauthorized)
                    .attach_printable("Internal API key header is not valid UTF-8")
            })?;

        let configured_key = state.conf.auth.get_inner().internal_api_key.peek();

        // A plain comparison, matching the router's own `AdminApiAuth`. Introducing the
        // workspace's first constant-time comparison dependency here would be inconsistent
        // without being meaningfully safer for an internal endpoint.
        if supplied_key != configured_key {
            Err(report!(ObservabilityError::Unauthorized)
                .attach_printable("Internal API key authentication failure"))?;
        }

        Ok(())
    }
}

/// Performs no authentication.
///
/// Only for routes that are deliberately public. Prefer keeping such routes in their own
/// unguarded scope — see [`crate::health_check`] — so that "unauthenticated" is visible in the
/// route tree rather than only at the call site.
#[derive(Debug, Default)]
pub struct NoAuth;

#[async_trait::async_trait]
impl Authenticate for NoAuth {
    async fn authenticate(
        &self,
        _request_headers: &HeaderMap,
        _state: &AppState,
    ) -> error_stack::Result<(), ObservabilityError> {
        Ok(())
    }
}

/// Requires a Bearer JWT in the `Authorization` header that the router confirms holds
/// `permission`.
///
/// The router keeps the signing secret, the revoked tokens and the roles, so it makes the whole
/// check; this only extracts the token and asks. Without a configured router every request is
/// refused with `503`.
#[derive(Debug)]
pub struct JwtAuth {
    /// A router permission name, such as `MerchantAlertWrite`.
    pub permission: &'static str,
}

#[async_trait::async_trait]
impl Authenticate for JwtAuth {
    async fn authenticate(
        &self,
        request_headers: &HeaderMap,
        state: &AppState,
    ) -> error_stack::Result<(), ObservabilityError> {
        let token = get_jwt_from_authorization_header(request_headers)?;
        let router = state.router_transport.as_deref().ok_or_else(|| {
            report!(ObservabilityError::RouterUnavailable)
                .attach_printable("No router is configured to check the JWT")
        })?;

        router
            .authorize_token(&token, self.permission)
            .await
            .map_err(|error| {
                report!(ObservabilityError::from(error)).attach_printable(format!(
                    "The router did not confirm the `{}` permission",
                    self.permission
                ))
            })
    }
}
