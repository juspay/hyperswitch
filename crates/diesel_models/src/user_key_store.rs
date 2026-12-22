use common_utils::encryption::Encryption;
#[cfg(feature = "postgres")]
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

#[cfg(feature = "postgres")]
use crate::schema::user_key_store;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Identifiable, Queryable, Selectable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = user_key_store, primary_key(user_id), check_for_backend(diesel::pg::Pg)))]
pub struct UserKeyStore {
    pub user_id: String,
    pub key: Encryption,
    pub created_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Insertable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = user_key_store))]
pub struct UserKeyStoreNew {
    pub user_id: String,
    pub key: Encryption,
    pub created_at: PrimitiveDateTime,
}
