use common_utils::id_type;
#[cfg(feature = "postgres")]
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

#[cfg(feature = "postgres")]
use crate::schema::card_issuers;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Queryable, Identifiable, Selectable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = card_issuers, check_for_backend(diesel::pg::Pg)))]
pub struct CardIssuer {
    pub id: id_type::CardIssuerId,
    pub issuer_name: String,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Queryable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
pub struct CardIssuerListItem {
    pub id: id_type::CardIssuerId,
    pub issuer_name: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(AsChangeset))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = card_issuers))]
pub struct UpdateCardIssuer {
    pub issuer_name: String,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "postgres", derive(Insertable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = card_issuers))]
pub struct NewCardIssuer {
    pub id: id_type::CardIssuerId,
    pub issuer_name: String,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}
