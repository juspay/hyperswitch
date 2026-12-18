use actix_web::{web, HttpRequest, Responder};
use api_models::admin::GeneratePaymentResponseHashKeyRequest;
use router_env::{instrument, Flow};

use super::app::AppState;
use crate::{
    core::{
        api_locking,
        payment_response_hash_key::{self, generate::HashKeyTarget},
    },
    services::api,
};

#[instrument(skip_all, fields(flow = ?Flow::PaymentResponseHashKeyGenerate))]
pub async fn generate_payment_response_hash_key(
    state: web::Data<AppState>,
    req: HttpRequest,
    json_payload: web::Json<GeneratePaymentResponseHashKeyRequest>,
) -> impl Responder {
    let flow = Flow::PaymentResponseHashKeyGenerate;
    let payload = json_payload.into_inner();

    let authenticator = match HashKeyTarget::try_from(&payload) {
        Ok(target) => target.jwt_authenticator(),
        Err(error) => return api::log_and_return_error_response(error),
    };

    Box::pin(api::server_wrap(
        flow,
        state,
        &req,
        payload,
        |state, auth_data, payload, _| {
            payment_response_hash_key::generate_payment_response_hash_key(
                state,
                auth_data.platform,
                payload,
            )
        },
        authenticator.as_ref(),
        api_locking::LockAction::NotApplicable,
    ))
    .await
}
