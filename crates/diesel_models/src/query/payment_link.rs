use diesel::associations::HasTable;

use super::generics;
use crate::{
    backend::schema::payment_link::dsl,
    payment_link::{PaymentLink, PaymentLinkNew},
    DatabaseConnectionWithContext, StorageResult,
};

impl PaymentLinkNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<PaymentLink> {
        generics::generic_insert(conn, self).await
    }
}

impl PaymentLink {
    pub async fn find_link_by_payment_link_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_link_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::payment_link_id.eq(payment_link_id.to_owned()),
        )
        .await
    }
}

impl_list_queries!(PaymentLink, "payment_link");
