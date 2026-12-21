use common_utils::{custom_serde, encryption::Encryption};
#[cfg(feature = "postgres")]
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

#[cfg(feature = "postgres")]
use crate::schema::merchant_key_store;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(Identifiable, Queryable, Selectable))]
#[cfg_attr(feature = "postgres", diesel(table_name = merchant_key_store, primary_key(merchant_id), check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
pub struct MerchantKeyStore {
    pub merchant_id: common_utils::id_type::MerchantId,
    pub key: Encryption,
    #[serde(with = "custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(Insertable))]
#[cfg_attr(feature = "postgres", diesel(table_name = merchant_key_store))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
pub struct MerchantKeyStoreNew {
    pub merchant_id: common_utils::id_type::MerchantId,
    pub key: Encryption,
    pub created_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, router_derive::DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(AsChangeset))]
#[cfg_attr(feature = "postgres", diesel(table_name = merchant_key_store))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
pub struct MerchantKeyStoreUpdateInternal {
    pub merchant_id: common_utils::id_type::MerchantId,
    pub key: Encryption,
}
