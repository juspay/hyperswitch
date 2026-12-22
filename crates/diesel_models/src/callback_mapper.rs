use common_enums::enums as common_enums;
use common_types::callback_mapper::CallbackMapperData;
#[cfg(feature = "postgres")]
use diesel::{Identifiable, Insertable, Queryable, Selectable};

#[cfg(feature = "postgres")]
use crate::schema::callback_mapper;

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    feature = "postgres",
    derive(Identifiable, Queryable, Selectable, Insertable)
)]
#[cfg_attr(feature = "deja", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = callback_mapper,  primary_key(id, type_), check_for_backend(diesel::pg::Pg)))]
pub struct CallbackMapper {
    pub id: String,
    pub type_: common_enums::CallbackMapperIdType,
    pub data: CallbackMapperData,
    pub created_at: time::PrimitiveDateTime,
    pub last_modified_at: time::PrimitiveDateTime,
}
