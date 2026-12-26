pub mod callback_routes;

use actix_web::{web, HttpRequest, HttpResponse};
use api_models::agentic_payments::{
    AgenticInstructionCancelRequest, AgenticInstructionCreateRequest,
};
use router_env::{instrument, Flow};

use super::{app::AppState, callback_tokens::CallbackTokenAuth};
use crate::{
    core::{agentic_payments::instructions, api_locking},
    services::{api, authentication as auth},
};

#[instrument(skip_all, fields(flow = ?Flow::AgenticInstructionCreate))]
pub async fn create_instruction(
    state: web::Data<AppState>,
    req: HttpRequest,
    json_payload: web::Json<AgenticInstructionCreateRequest>,
) -> HttpResponse {
    let flow = Flow::AgenticInstructionCreate;
    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, request, _| {
            instructions::create_instruction(state, auth.platform, auth.profile, request)
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: true,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::AgenticInstructionReturn))]
pub async fn instruction_return(
    state: web::Data<AppState>,
    req: HttpRequest,
    path: web::Path<(String, String)>,
) -> HttpResponse {
    let flow = Flow::AgenticInstructionReturn;
    let (session_id, callback_token) = path.into_inner();
    let callback_auth = CallbackTokenAuth::new(
        &callback_routes::AgenticInstructionCallbackFields::RedirectResponse(&session_id),
        &callback_token,
    );
    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        session_id,
        |state, merchant_id, session_id, _| {
            instructions::customer_return(state, merchant_id, session_id)
        },
        &callback_auth,
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::AgenticInstructionSessionRetrieve))]
pub async fn retrieve_instruction_session(
    state: web::Data<AppState>,
    req: HttpRequest,
    path: web::Path<String>,
) -> HttpResponse {
    let flow = Flow::AgenticInstructionSessionRetrieve;
    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        path.into_inner(),
        |state, auth: auth::AuthenticationData, session_id, _| {
            instructions::retrieve_instruction_session(state, auth.platform, session_id)
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: true,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::AgenticInstructionCancel))]
pub async fn cancel_instruction(
    state: web::Data<AppState>,
    req: HttpRequest,
    json_payload: web::Json<AgenticInstructionCancelRequest>,
) -> HttpResponse {
    let flow = Flow::AgenticInstructionCancel;
    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        |state, auth: auth::AuthenticationData, request, _| {
            instructions::cancel_instruction(state, auth.platform, request)
        },
        &auth::HeaderAuth(auth::ApiKeyAuth {
            allow_connected_scope_operation: true,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}
