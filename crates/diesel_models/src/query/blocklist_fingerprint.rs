use diesel::associations::HasTable;

use super::generics;
use crate::{
    backend::schema::blocklist_fingerprint::dsl,
    blocklist_fingerprint::{BlocklistFingerprint, BlocklistFingerprintNew},
    DatabaseConnectionWithContext, StorageResult,
};

impl BlocklistFingerprintNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<BlocklistFingerprint> {
        generics::generic_insert(conn, self).await
    }
}

impl BlocklistFingerprint {
    pub async fn find_by_merchant_id_fingerprint_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        fingerprint_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::fingerprint_id.eq(fingerprint_id.to_owned())),
        )
        .await
    }
}
