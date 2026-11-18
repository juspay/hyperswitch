use api_models::observability::alert_manager::alerts_info::{
    AlertsInfoCreateRequest, AlertsInfoResponse,
};
use error_stack::ResultExt;

use crate::{
    db::alerts_info::AlertsInfoInterface,
    domain_models::{alerts_info::AlertsInfo, behaviour::Conversion},
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn create_alert_info(
    state: AppState,
    request: AlertsInfoCreateRequest,
) -> AlertManagerResponse<AlertsInfoResponse> {
    let alert = AlertsInfo::try_from(request)?;
    let stored = state
        .store
        .insert_alert_info(alert.construct_new())
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to insert into alerts_info")?;
    Ok(ApplicationResponse::json(
        AlertsInfo::convert_back(stored).into(),
    ))
}
