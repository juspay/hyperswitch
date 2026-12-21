use diesel::associations::HasTable;

use super::generics;
use crate::{
    backend::schema::locker_mock_up::dsl,
    locker_mock_up::{LockerMockUp, LockerMockUpNew},
    DatabaseConnectionWithContext, StorageResult,
};

impl LockerMockUpNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<LockerMockUp> {
        generics::generic_insert(conn, self).await
    }
}

impl LockerMockUp {
    pub async fn find_by_card_id(
        conn: &DatabaseConnectionWithContext<'_>,
        card_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::card_id.eq(card_id.to_owned()),
        )
        .await
    }

    pub async fn delete_by_card_id(
        conn: &DatabaseConnectionWithContext<'_>,
        card_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_delete_one_with_result::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::card_id.eq(card_id.to_owned()),
        )
        .await
    }
}
