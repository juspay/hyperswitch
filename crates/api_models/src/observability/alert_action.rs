use common_enums::observability::alert_action::AlertActionStatus;
use common_types::observability::alert_action::AlertActionConfig;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

#[derive(Clone, Debug, Deserialize)]
pub struct AlertActionCreateRequest {
    pub user_id: String,
    pub rule_id: String,
    #[serde(flatten)]
    pub config: AlertActionConfig,
    pub priority: Option<i32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AlertActionConfigUpdateRequest {
    pub user_id: String,
    pub version: i32,
    #[serde(flatten)]
    pub config: AlertActionConfig,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "update_type", rename_all = "snake_case")]
pub enum AlertActionUpdateRequest {
    Status { status: AlertActionStatus },
    Priority { priority: i32 },
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AlertActionListConstraints {
    pub rule_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertActionResponse {
    pub id: String,
    pub version: i32,
    pub rule_id: String,
    #[serde(flatten)]
    pub config: AlertActionConfig,
    pub status: AlertActionStatus,
    pub priority: i32,
    pub created_by: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertActionListResponse {
    pub items: Vec<AlertActionResponse>,
}
