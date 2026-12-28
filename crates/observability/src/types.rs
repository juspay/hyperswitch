use actix_web::http::{
    header::{HeaderName, HeaderValue},
    StatusCode,
};

#[derive(Debug)]
pub enum ApplicationResponse<R> {
    Json {
        data: R,
        status: StatusCode,
    },
    JsonWithHeaders {
        data: R,
        headers: Vec<(HeaderName, HeaderValue)>,
    },
    StatusOk,
    TextPlain(String),
}

impl<R> ApplicationResponse<R> {
    pub fn json(data: R) -> Self {
        Self::Json {
            data,
            status: StatusCode::OK,
        }
    }

    pub fn json_created(data: R) -> Self {
        Self::Json {
            data,
            status: StatusCode::CREATED,
        }
    }
}

pub type ObservabilityResponse<T> = common_utils::errors::CustomResult<
    ApplicationResponse<T>,
    crate::errors::ObservabilityAppError,
>;
