use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, strum::EnumIter)]
#[serde(rename_all = "snake_case")]
pub enum HealthComponent {
    #[serde(rename = "self")]
    Observability,
    Database,
    Grafana,
    GrafanaCloudwatch,
    GrafanaLoki,
}
