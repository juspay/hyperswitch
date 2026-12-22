use actix_web::HttpRequest;
#[cfg(feature = "v1")]
use actix_web::{web, Responder};
#[cfg(feature = "v1")]
use api_models::admin::GeneratePaymentResponseHashKeyRequest;
#[cfg(feature = "v1")]
use router_env::{instrument, Flow};

#[cfg(feature = "v1")]
use super::app::AppState;
#[cfg(feature = "v1")]
use crate::core::{api_locking, payment_response_hash_key::HashKeyTarget};
#[cfg(feature = "v1")]
use crate::{core::payment_response_hash_key, services::api};

#[cfg(feature = "v1")]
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
