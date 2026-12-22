#[cfg(feature = "postgres")]
use diesel::{Identifiable, Queryable, Selectable};
use hyperswitch_masking::Secret;

#[cfg(feature = "postgres")]
use crate::schema_v2::revenue_recovery_retry_stats;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Queryable, Identifiable, Selectable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = revenue_recovery_retry_stats, check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "postgres", diesel(primary_key(cluster_key)))]
pub struct RevenueRecoveryRetryStats {
    pub cluster_key: String,
    pub stats: Secret<serde_json::Value>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(diesel::Insertable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = revenue_recovery_retry_stats))]
pub struct RevenueRecoveryRetryStatsNew {
    pub cluster_key: String,
    pub stats: Secret<serde_json::Value>,
}
