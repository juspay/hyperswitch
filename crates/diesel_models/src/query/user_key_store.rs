use super::generics;
use crate::{
    backend::{schema::user_key_store::dsl, HasTable},
    user_key_store::{UserKeyStore, UserKeyStoreNew},
    DatabaseConnectionWithContext, StorageResult,
};

impl UserKeyStoreNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<UserKeyStore> {
        generics::generic_insert(conn, self).await
    }
}

impl UserKeyStore {
    pub async fn get_all_user_key_stores(
        conn: &DatabaseConnectionWithContext<'_>,
        from: u32,
        limit: u32,
    ) -> StorageResult<Vec<Self>> {
        generics::generic_filter::<
            <Self as HasTable>::Table,
            _,
            crate::backend::NoOrder<
                <<Self as HasTable>::Table as crate::backend::Table>::PrimaryKey,
            >,
            _,
        >(
            conn,
            dsl::user_id.ne_all(vec!["".to_string()]),
            Some(limit.into()),
            Some(from.into()),
            None,
        )
        .await
    }

    pub async fn find_by_user_id(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::user_id.eq(user_id.to_owned()),
        )
        .await
    }
}
