use crate::types::{ApplicationResponse, ObservabilityResponse};

pub async fn health_check() -> ObservabilityResponse<()> {
    Ok(ApplicationResponse::TextPlain("OK".to_string()))
}
