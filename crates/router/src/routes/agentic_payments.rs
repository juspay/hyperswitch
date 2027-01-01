pub mod callback_routes;

use actix_web::{web, HttpRequest, HttpResponse};
use api_models::agentic_payments::{
    AgenticInstructionCancelRequest, AgenticInstructionCreateRequest,
};
use common_utils::id_type;
use router_env::{instrument, Flow};

use super::{app::AppState, callback_tokens::CallbackTokenAuth};
use crate::{
    core::{agentic_payments::instructions, api_locking},
    headers,
    services::{api, authentication as auth},
    types::domain,
};

#[instrument(skip_all, fields(flow = ?Flow::AgenticInstructionCreate))]
pub async fn create_instruction(
    state: web::Data<AppState>,
    req: HttpRequest,
    json_payload: web::Json<AgenticInstructionCreateRequest>,
) -> HttpResponse {
    let flow = Flow::AgenticInstructionCreate;
    let customer_id = auth::HeaderMapStruct::new(req.headers())
        .get_id_type_from_header::<id_type::GlobalCustomerId>(headers::X_CUSTOMER_ID)
        .map_err(|error| error.current_context().clone());
    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        move |state, auth: auth::AuthenticationData, request, _| {
            let customer_id = customer_id.clone();
            async move {
                let customer_id = customer_id?;
                Box::pin(instructions::create_instruction(
                    state,
                    auth.platform.get_processor().clone(),
                    auth.platform.get_provider().get_provider_merchant_id(),
                    auth.profile,
                    customer_id,
                    request,
                ))
                .await
            }
        },
        &auth::HeaderAuth(auth::V2ApiKeyAuth {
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
        |state, platform: domain::Platform, session_id, _| {
            instructions::customer_return(state, platform.get_processor().clone(), session_id)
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
            instructions::retrieve_instruction_session(
                state,
                auth.platform.get_processor().clone(),
                session_id,
            )
        },
        &auth::HeaderAuth(auth::V2ApiKeyAuth {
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
    let customer_id = auth::HeaderMapStruct::new(req.headers())
        .get_id_type_from_header::<id_type::GlobalCustomerId>(headers::X_CUSTOMER_ID)
        .map_err(|error| error.current_context().clone());
    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        json_payload.into_inner(),
        move |state, auth: auth::AuthenticationData, request, _| {
            let customer_id = customer_id.clone();
            async move {
                let customer_id = customer_id?;
                instructions::cancel_instruction(
                    state,
                    auth.platform.get_processor().clone(),
                    customer_id,
                    request,
                )
                .await
            }
        },
        &auth::HeaderAuth(auth::V2ApiKeyAuth {
            allow_connected_scope_operation: true,
            allow_platform_self_operation: false,
        }),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}
