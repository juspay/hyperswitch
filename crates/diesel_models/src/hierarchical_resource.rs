use common_utils::{encryption::Encryption, id_type};
#[cfg(feature = "postgres")]
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use hyperswitch_masking::Secret;

#[cfg(feature = "postgres")]
use crate::schema::hierarchical_resources;

#[derive(Clone, Debug, router_derive::DebugAsDisplay, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Identifiable, Queryable, Selectable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = hierarchical_resources, primary_key(id), check_for_backend(diesel::pg::Pg)))]
pub struct HierarchicalResource {
    pub id: id_type::ResourceId,
    pub resource_type: String,
    pub scope: String,
    pub scope_id: String,
    pub data: Secret<serde_json::Value>,
    pub encrypted_data: Option<Encryption>,
    pub created_by: String,
    pub created_at: time::PrimitiveDateTime,
    pub modified_at: time::PrimitiveDateTime,
}

#[derive(Clone, Debug, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(Insertable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = hierarchical_resources))]
pub struct HierarchicalResourceNew {
    pub id: id_type::ResourceId,
    pub resource_type: String,
    pub scope: String,
    pub scope_id: String,
    pub data: Secret<serde_json::Value>,
    pub encrypted_data: Option<Encryption>,
    pub created_by: String,
    pub created_at: time::PrimitiveDateTime,
    pub modified_at: time::PrimitiveDateTime,
}

#[derive(Clone, Debug, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(AsChangeset))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = hierarchical_resources))]
pub struct HierarchicalResourceUpdateInternal {
    pub data: Option<Secret<serde_json::Value>>,
    pub modified_at: time::PrimitiveDateTime,
}
