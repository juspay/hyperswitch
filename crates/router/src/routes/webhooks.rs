#[cfg(feature = "v1")]
pub mod webhook_routes;

use actix_web::{web, HttpRequest, Responder};
use hyperswitch_masking::Secret;
use router_env::{instrument, Flow};

use super::app::AppState;
use crate::{
    core::{api_locking, webhooks},
    events::api_logs::WebhookRequestPayload,
    services::{api, authentication as auth},
};

#[instrument(skip_all, fields(flow = ?Flow::IncomingWebhookReceive))]
#[cfg(feature = "v1")]
pub async fn receive_incoming_webhook(
    state: web::Data<AppState>,
    req: HttpRequest,
    body: web::Bytes,
    path: web::Path<(common_utils::id_type::MerchantId, String)>,
) -> impl Responder {
    let flow = Flow::IncomingWebhookReceive;
    let (merchant_id, connector_id_or_name) = path.into_inner();

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        WebhookRequestPayload {
            connector: connector_id_or_name.clone(),
        },
        |state, auth, _, req_state| {
            webhooks::incoming_webhooks_wrapper(
                state.to_owned(),
                req_state,
                &req,
                auth.platform,
                &connector_id_or_name,
                body.clone(),
                false,
                auth.merchant_connector_account,
                auth.pending_candidate_token,
            )
        },
        &auth::webhook::MerchantConnectorWebhookAuth {
            merchant_id,
            credentials: None,
        },
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[cfg(feature = "v1")]
#[instrument(skip_all, fields(flow = ?Flow::IncomingWebhookReceive))]
pub async fn receive_incoming_webhook_with_token_by_connector_id(
    state: web::Data<AppState>,
    req: HttpRequest,
    body: web::Bytes,
    path: web::Path<(
        Secret<String>,
        String,
        common_utils::id_type::MerchantId,
        common_utils::id_type::MerchantConnectorAccountId,
    )>,
) -> impl Responder {
    let flow = Flow::IncomingWebhookReceive;
    let (token, connector_name, merchant_id, connector_id) = path.into_inner();

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        WebhookRequestPayload {
            connector: connector_name.clone(),
        },
        |state, auth, _, req_state| {
            webhooks::incoming_webhooks_wrapper(
                state.to_owned(),
                req_state,
                &req,
                auth.platform,
                connector_id.get_string_repr(),
                body.clone(),
                false,
                auth.merchant_connector_account,
                auth.pending_candidate_token,
            )
        },
        &auth::webhook::MerchantConnectorWebhookAuth {
            merchant_id,
            credentials: Some(auth::webhook::WebhookTokenCredentials {
                connector_name: connector_name.clone(),
                connector_id: connector_id.clone(),
                token,
            }),
        },
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[cfg(feature = "v1")]
#[instrument(skip_all, fields(flow = ?Flow::IncomingRelayWebhookReceive))]
pub async fn receive_incoming_relay_webhook(
    state: web::Data<AppState>,
    req: HttpRequest,
    body: web::Bytes,
    path: web::Path<(
        common_utils::id_type::MerchantId,
        common_utils::id_type::MerchantConnectorAccountId,
    )>,
) -> impl Responder {
    let flow = Flow::IncomingWebhookReceive;
    let (merchant_id, connector_id) = path.into_inner();
    let is_relay_webhook = true;

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        WebhookRequestPayload {
            connector: connector_id.get_string_repr().to_string(),
        },
        |state, auth, _, req_state| {
            webhooks::incoming_webhooks_wrapper(
                state.to_owned(),
                req_state,
                &req,
                auth.platform,
                connector_id.get_string_repr(),
                body.clone(),
                is_relay_webhook,
                // Relay webhooks authenticate via MerchantIdAuth: no connector
                // webhook token is presented, so there is no authenticator-fetched
                // merchant connector account to reuse and no pending candidate
                // token to promote.
                None,
                None,
            )
        },
        &auth::MerchantIdAuth(merchant_id),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[cfg(feature = "v2")]
#[instrument(skip_all, fields(flow = ?Flow::IncomingRelayWebhookReceive))]
pub async fn receive_incoming_relay_webhook(
    state: web::Data<AppState>,
    req: HttpRequest,
    body: web::Bytes,
    path: web::Path<(
        common_utils::id_type::MerchantId,
        common_utils::id_type::ProfileId,
        common_utils::id_type::MerchantConnectorAccountId,
    )>,
) -> impl Responder {
    let flow = Flow::IncomingWebhookReceive;
    let (merchant_id, profile_id, connector_id) = path.into_inner();
    let is_relay_webhook = true;

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        WebhookRequestPayload {
            connector: connector_id.clone(),
        },
        |state, auth, _, req_state| {
            webhooks::incoming_webhooks_wrapper(
                state.to_owned(),
                req_state,
                &req,
                auth.platform,
                auth.profile,
                &connector_id,
                body.clone(),
                is_relay_webhook,
            )
        },
        &auth::MerchantIdAndProfileIdAuth {
            merchant_id,
            profile_id,
        },
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::IncomingWebhookReceive))]
#[cfg(feature = "v2")]
pub async fn receive_incoming_webhook(
    state: web::Data<AppState>,
    req: HttpRequest,
    body: web::Bytes,
    path: web::Path<(
        common_utils::id_type::MerchantId,
        common_utils::id_type::ProfileId,
        common_utils::id_type::MerchantConnectorAccountId,
    )>,
) -> impl Responder {
    let flow = Flow::IncomingWebhookReceive;
    let (merchant_id, profile_id, connector_id) = path.into_inner();

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        WebhookRequestPayload {
            connector: connector_id.clone(),
        },
        |state, auth, _, req_state| {
            webhooks::incoming_webhooks_wrapper(
                state.to_owned(),
                req_state,
                &req,
                auth.platform,
                auth.profile,
                &connector_id,
                body.clone(),
                false,
            )
        },
        &auth::MerchantIdAndProfileIdAuth {
            merchant_id,
            profile_id,
        },
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[cfg(feature = "v1")]
#[instrument(skip_all, fields(flow = ?Flow::IncomingNetworkTokenWebhookReceive))]
pub async fn receive_network_token_requestor_incoming_webhook(
    state: web::Data<AppState>,
    req: HttpRequest,
    body: web::Bytes,
    _path: web::Path<String>,
) -> impl Responder {
    let flow = Flow::IncomingNetworkTokenWebhookReceive;

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        (),
        |state, _: (), _, _| {
            webhooks::network_token_incoming_webhooks_wrapper(state.to_owned(), &req, body.clone())
        },
        &auth::NoAuth,
        api_locking::LockAction::NotApplicable,
    ))
    .await
}
