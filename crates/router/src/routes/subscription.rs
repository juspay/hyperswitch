//! Analysis for usage of Subscription in Payment flows
//!
//! Functions that are used to perform the api level configuration and retrieval
//! of various types under Subscriptions.

use std::str::FromStr;

use actix_web::{web, HttpRequest, HttpResponse, Responder};
use api_models::subscription as subscription_types;
use error_stack::report;
use hyperswitch_domain_models::errors;
use router_env::{tracing::instrument, Flow};

use crate::{
    core::api_locking,
    headers::X_PROFILE_ID,
    routes::AppState,
    services::{api as oss_api, authentication as auth, authorization::permissions::Permission},
    types::domain,
};

fn extract_profile_id(req: &HttpRequest) -> Result<common_utils::id_type::ProfileId, HttpResponse> {
    let header_value = req.headers().get(X_PROFILE_ID).ok_or_else(|| {
        HttpResponse::BadRequest().json(
            errors::api_error_response::ApiErrorResponse::MissingRequiredField {
                field_name: X_PROFILE_ID.into(),
            },
        )
    })?;

    let profile_str = header_value.to_str().unwrap_or_default();

    if profile_str.is_empty() {
        return Err(HttpResponse::BadRequest().json(
            errors::api_error_response::ApiErrorResponse::MissingRequiredField {
                field_name: X_PROFILE_ID.into(),
            },
        ));
    }

    common_utils::id_type::ProfileId::from_str(profile_str).map_err(|_| {
        HttpResponse::BadRequest().json(
            errors::api_error_response::ApiErrorResponse::InvalidDataValue {
                field_name: X_PROFILE_ID.into(),
            },
        )
    })
}

/// The profile in the request header must match the profile the caller is authenticated for.
fn resolve_profile_id(
    auth_profile: Option<&domain::Profile>,
    header_profile_id: &common_utils::id_type::ProfileId,
) -> Result<
    common_utils::id_type::ProfileId,
    error_stack::Report<errors::api_error_response::ApiErrorResponse>,
> {
    match auth_profile {
        Some(profile) if profile.get_id() != header_profile_id => Err(report!(
            errors::api_error_response::ApiErrorResponse::PreconditionFailed {
                message: "Profile id authentication failed. Please use the correct JWT token"
                    .to_string(),
            }
        )),
        _ => Ok(header_profile_id.clone()),
    }
}

#[instrument(skip_all)]
pub async fn create_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    json_payload: web::Json<subscription_types::CreateSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::CreateSubscription;
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };

    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        move |state, auth: auth::AuthenticationData, payload, _| {
            let profile_id = resolve_profile_id(auth.profile.as_ref(), &profile_id);
            async move {
                Box::pin(subscriptions::create_subscription(
                    state.into(),
                    auth.platform,
                    profile_id?,
                    payload,
                ))
                .await
            }
        },
        auth::auth_type(
            &auth::HeaderAuth(auth::ApiKeyAuth {
                allow_connected_scope_operation: false,
                allow_platform_self_operation: false,
            }),
            &auth::JWTAuth {
                permission: Permission::ProfileSubscriptionWrite,
                allow_connected: false,
                allow_platform: false,
            },
            req.headers(),
        ),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn pause_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    subscription_id: web::Path<common_utils::id_type::SubscriptionId>,
    json_payload: web::Json<subscription_types::PauseSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::PauseSubscription;
    let subscription_id = subscription_id.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, payload, _| {
            subscriptions::pause_subscription(
                state.into(),
                auth.platform,
                profile_id.clone(),
                subscription_id.clone(),
                payload.clone(),
            )
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: false,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn resume_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    subscription_id: web::Path<common_utils::id_type::SubscriptionId>,
    json_payload: web::Json<subscription_types::ResumeSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::ResumeSubscription;
    let subscription_id = subscription_id.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, payload, _| {
            subscriptions::resume_subscription(
                state.into(),
                auth.platform,
                profile_id.clone(),
                subscription_id.clone(),
                payload.clone(),
            )
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: false,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn cancel_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    subscription_id: web::Path<common_utils::id_type::SubscriptionId>,
    json_payload: web::Json<subscription_types::CancelSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::CancelSubscription;
    let subscription_id = subscription_id.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, payload, _| {
            subscriptions::cancel_subscription(
                state.into(),
                auth.platform,
                profile_id.clone(),
                subscription_id.clone(),
                payload.clone(),
            )
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: false,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn confirm_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    subscription_id: web::Path<common_utils::id_type::SubscriptionId>,
    json_payload: web::Json<subscription_types::ConfirmSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::ConfirmSubscription;
    let subscription_id = subscription_id.into_inner();
    let payload = json_payload.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };

    let api_auth = auth::ApiKeyAuth::default();

    let (auth_type, _) = {
        #[cfg(feature = "v1")]
        {
            match auth::check_sdk_auth_and_get_auth(req.headers(), &payload, api_auth) {
                Ok(auth) => auth,
                Err(err) => {
                    return oss_api::log_and_return_error_response(error_stack::report!(err))
                }
            }
        }
        #[cfg(feature = "v2")]
        {
            match auth::check_client_secret_and_get_auth(req.headers(), &payload, api_auth) {
                Ok(auth) => auth,
                Err(err) => {
                    return oss_api::log_and_return_error_response(error_stack::report!(err))
                }
            }
        }
    };

    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        payload,
        |state, auth, mut payload, _| {
            if let Some(client_secret) = auth.client_secret {
                payload.client_secret = Some(subscription_types::ClientSecret::new(client_secret));
            }
            let profile_id = resolve_profile_id(auth.profile.as_ref(), &profile_id);
            let subscription_id = subscription_id.clone();

            async move {
                Box::pin(subscriptions::confirm_subscription(
                    state.into(),
                    auth.platform,
                    profile_id?,
                    payload,
                    subscription_id,
                ))
                .await
            }
        },
        auth::auth_type(
            &*auth_type,
            &auth::JWTAuth {
                permission: Permission::ProfileSubscriptionWrite,
                allow_connected: false,
                allow_platform: false,
            },
            req.headers(),
        ),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn get_subscription_items(
    state: web::Data<AppState>,
    req: HttpRequest,
    query: web::Query<subscription_types::GetSubscriptionItemsQuery>,
) -> impl Responder {
    let flow = Flow::GetSubscriptionItemsForSubscription;
    let api_auth = auth::ApiKeyAuth::default();
    let payload = query.into_inner();

    let profile_id = match extract_profile_id(&req) {
        Ok(profile_id) => profile_id,
        Err(response) => return response,
    };

    let (auth_type, _) = {
        #[cfg(feature = "v1")]
        {
            match auth::check_sdk_auth_and_get_auth(req.headers(), &payload, api_auth) {
                Ok(auth) => auth,
                Err(err) => {
                    return oss_api::log_and_return_error_response(error_stack::report!(err))
                }
            }
        }
        #[cfg(feature = "v2")]
        {
            match auth::check_client_secret_and_get_auth(req.headers(), &payload, api_auth) {
                Ok(auth) => auth,
                Err(err) => {
                    return oss_api::log_and_return_error_response(error_stack::report!(err))
                }
            }
        }
    };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        payload,
        |state, auth, mut query, _| {
            if let Some(client_secret) = auth.client_secret {
                query.client_secret = Some(subscription_types::ClientSecret::new(client_secret));
            }

            let profile_id = resolve_profile_id(auth.profile.as_ref(), &profile_id);

            async move {
                Box::pin(subscriptions::get_subscription_items(
                    state.into(),
                    auth.platform,
                    profile_id?,
                    query,
                ))
                .await
            }
        },
        auth::auth_type(
            &*auth_type,
            &auth::JWTAuth {
                permission: Permission::ProfileSubscriptionRead,
                allow_connected: false,
                allow_platform: false,
            },
            req.headers(),
        ),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

/// Add support for get subscription by id
#[instrument(skip_all)]
pub async fn get_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    subscription_id: web::Path<common_utils::id_type::SubscriptionId>,
) -> impl Responder {
    let flow = Flow::GetSubscription;
    let subscription_id = subscription_id.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };

    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        (),
        |state, auth: auth::AuthenticationData, _, _| {
            let profile_id = resolve_profile_id(auth.profile.as_ref(), &profile_id);
            let subscription_id = subscription_id.clone();

            async move {
                Box::pin(subscriptions::get_subscription(
                    state.into(),
                    auth.platform,
                    profile_id?,
                    subscription_id,
                ))
                .await
            }
        },
        auth::auth_type(
            &auth::HeaderAuth(auth::ApiKeyAuth {
                allow_connected_scope_operation: false,
                allow_platform_self_operation: false,
            }),
            &auth::JWTAuth {
                permission: Permission::ProfileSubscriptionRead,
                allow_connected: false,
                allow_platform: false,
            },
            req.headers(),
        ),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn create_and_confirm_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    json_payload: web::Json<subscription_types::CreateAndConfirmSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::CreateAndConfirmSubscription;
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, payload, _| {
            let profile_id = resolve_profile_id(auth.profile.as_ref(), &profile_id);

            async move {
                Box::pin(subscriptions::create_and_confirm_subscription(
                    state.into(),
                    auth.platform,
                    profile_id?,
                    payload,
                ))
                .await
            }
        },
        auth::auth_type(
            &auth::HeaderAuth(auth::ApiKeyAuth {
                allow_connected_scope_operation: false,
                allow_platform_self_operation: false,
            }),
            &auth::JWTAuth {
                permission: Permission::ProfileSubscriptionWrite,
                allow_connected: false,
                allow_platform: false,
            },
            req.headers(),
        ),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

/// add support for get subscription estimate
#[instrument(skip_all)]
pub async fn get_estimate(
    state: web::Data<AppState>,
    req: HttpRequest,
    query: web::Query<subscription_types::EstimateSubscriptionQuery>,
) -> impl Responder {
    let flow = Flow::GetSubscriptionEstimate;
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let api_auth = auth::ApiKeyAuth {
        allow_connected_scope_operation: false,
        allow_platform_self_operation: false,
    };
    let payload = query.into_inner();
    // Publishable-key requests must carry a subscription client secret, which the core
    // validates; a bare publishable key is not sufficient.
    let (auth_type, _auth_flow) =
        match auth::check_sdk_auth_and_get_auth(req.headers(), &payload, api_auth) {
            Ok(auth) => auth,
            Err(err) => return oss_api::log_and_return_error_response(report!(err)),
        };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        payload,
        |state, auth, mut query, _| {
            if let Some(client_secret) = auth.client_secret {
                query.client_secret = Some(subscription_types::ClientSecret::new(client_secret));
            }
            subscriptions::get_estimate(state.into(), auth.platform, profile_id.clone(), query)
        },
        &*auth_type,
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn update_subscription(
    state: web::Data<AppState>,
    req: HttpRequest,
    subscription_id: web::Path<common_utils::id_type::SubscriptionId>,
    json_payload: web::Json<subscription_types::UpdateSubscriptionRequest>,
) -> impl Responder {
    let flow = Flow::UpdateSubscription;
    let subscription_id = subscription_id.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };
    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, payload, _| {
            subscriptions::update_subscription(
                state.into(),
                auth.platform,
                profile_id.clone(),
                subscription_id.clone(),
                payload.clone(),
            )
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: false,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all)]
pub async fn list_subscriptions(
    state: web::Data<AppState>,
    req: HttpRequest,
    query: web::Query<subscription_types::ListSubscriptionQuery>,
) -> impl Responder {
    let flow = Flow::GetSubscription;
    let query = query.into_inner();
    let profile_id = match extract_profile_id(&req) {
        Ok(id) => id,
        Err(response) => return response,
    };

    Box::pin(oss_api::server_wrap(
        flow,
        state,
        &req,
        (),
        |state, auth: auth::AuthenticationData, _, _| {
            let profile_id = resolve_profile_id(auth.profile.as_ref(), &profile_id);
            let query = query.clone();

            async move {
                Box::pin(subscriptions::list_subscriptions(
                    state.into(),
                    auth.platform,
                    profile_id?,
                    query,
                ))
                .await
            }
        },
        auth::auth_type(
            &auth::HeaderAuth(auth::ApiKeyAuth {
                allow_connected_scope_operation: false,
                allow_platform_self_operation: false,
            }),
            &auth::JWTAuth {
                permission: Permission::ProfileSubscriptionRead,
                allow_connected: false,
                allow_platform: false,
            },
            req.headers(),
        ),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}
