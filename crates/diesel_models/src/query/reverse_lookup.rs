#[cfg(feature = "postgres")]
use error_stack::ResultExt;

use super::generics;
#[cfg(feature = "kv_store")]
use crate::kv;
use crate::{
    backend::{schema::reverse_lookup::dsl, HasTable},
    reverse_lookup::{ReverseLookup, ReverseLookupNew},
    DatabaseConnectionWithContext, StorageResult,
};

impl ReverseLookupNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<ReverseLookup> {
        generics::generic_insert(conn, self).await
    }

    pub async fn batch_insert(
        reverse_lookups: Vec<Self>,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<()> {
        generics::generic_insert::<_, _, ReverseLookup>(conn, reverse_lookups).await?;
        Ok(())
    }

    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for reverse lookup")
    }
}
impl ReverseLookup {
    pub async fn find_by_lookup_id(
        lookup_id: &str,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::lookup_id.eq(lookup_id.to_owned()),
        )
        .await
    }
}
