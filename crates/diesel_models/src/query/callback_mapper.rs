use diesel::associations::HasTable;

use super::generics;
use crate::{
    backend::schema::callback_mapper::dsl, callback_mapper::CallbackMapper,
    DatabaseConnectionWithContext, StorageResult,
};

impl CallbackMapper {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Self> {
        generics::generic_insert(conn, self).await
    }

    pub async fn find_by_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::id.eq(id.to_owned()),
        )
        .await
    }
}
