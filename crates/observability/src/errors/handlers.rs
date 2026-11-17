use actix_web::{
    dev::ServiceResponse, http::StatusCode, middleware::ErrorHandlerResponse, HttpRequest,
    HttpResponse, ResponseError,
};
use router_env::logger;

use super::ObservabilityAppError;

pub fn custom_error_handlers<B: actix_web::body::MessageBody + 'static>(
    res: ServiceResponse<B>,
) -> actix_web::Result<ErrorHandlerResponse<B>> {
    let error = match res.status() {
        StatusCode::METHOD_NOT_ALLOWED => ObservabilityAppError::InvalidHttpMethod,
        _ => ObservabilityAppError::InvalidRequestUrl,
    };
    logger::warn!(%error, "Client error occurred");
    let (req, response) = res.into_parts();
    let response = match response.error() {
        Some(_) => response.map_into_boxed_body(),
        None => error.error_response().map_into_boxed_body(),
    };
    Ok(ErrorHandlerResponse::Response(
        ServiceResponse::new(req, response).map_into_right_body(),
    ))
}

pub async fn default_handler(_req: HttpRequest) -> HttpResponse {
    logger::warn!("Route does not exist");
    ObservabilityAppError::InvalidRequestUrl.error_response()
}
