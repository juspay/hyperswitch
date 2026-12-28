use std::future::Future;

use actix_web::{web, HttpRequest, HttpResponse, ResponseError};
use api_models::errors::types::ApiErrorResponse;
use common_utils::errors::{CustomResult, ErrorSwitch};
use router_env::logger;

use crate::{routes::AppState, services::auth::AuthValidator, types::ApplicationResponse};

pub async fn server_wrap<F, Fut, T, E, A>(
    state: web::Data<AppState>,
    req: &HttpRequest,
    func: F,
    auth: A,
) -> HttpResponse
where
    A: AuthValidator,
    F: FnOnce(AppState, A::AuthData) -> Fut,
    Fut: Future<Output = CustomResult<ApplicationResponse<T>, E>>,
    T: serde::Serialize,
    E: ErrorSwitch<ApiErrorResponse> + std::error::Error + Send + Sync + 'static,
{
    let auth_data = match auth.validate(req, state.get_ref().clone()).await {
        Ok(data) => data,
        Err(error) => return log_and_return_error_response(error),
    };
    match func(state.get_ref().clone(), auth_data).await {
        Ok(response) => http_response_from_application(response),
        Err(error) => log_and_return_error_response(error),
    }
}

pub fn log_and_return_error_response<E>(error: error_stack::Report<E>) -> HttpResponse
where
    E: ErrorSwitch<ApiErrorResponse> + std::error::Error + Send + Sync + 'static,
{
    logger::error!(?error);
    ErrorSwitch::<ApiErrorResponse>::switch(error.current_context()).error_response()
}

pub fn http_response_from_application<T: serde::Serialize>(
    response: ApplicationResponse<T>,
) -> HttpResponse {
    match response {
        ApplicationResponse::Json { data, status } => HttpResponse::build(status).json(data),
        ApplicationResponse::JsonWithHeaders { data, headers } => headers
            .into_iter()
            .fold(HttpResponse::Ok(), |mut response, header| {
                response.append_header(header);
                response
            })
            .json(data),
        ApplicationResponse::StatusOk => HttpResponse::Ok().finish(),
        ApplicationResponse::TextPlain(text) => {
            HttpResponse::Ok().content_type("text/plain").body(text)
        }
    }
}
