use common_utils::types::user::ThemeLineage;
#[cfg(feature = "postgres")]
use diesel::{result::Error as DieselError, QueryDsl};
use error_stack::report;
#[cfg(feature = "postgres")]
use error_stack::ResultExt;

#[cfg(feature = "postgres")]
use crate::query::generics::db_metrics::DatabaseOperation;
use crate::{
    backend::{schema::themes::dsl, BoxedPred, HasTable, Predicate},
    errors::DatabaseError,
    query::generics,
    user::theme::{Theme, ThemeNew, ThemeUpdate, ThemeUpdateInternal},
    DatabaseConnectionWithContext, StorageResult,
};

impl ThemeNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Theme> {
        generics::generic_insert(conn, self).await
    }
}

impl Theme {
    fn lineage_filter(lineage: ThemeLineage) -> BoxedPred<<Self as HasTable>::Table> {
        match lineage {
            ThemeLineage::Tenant { tenant_id } => (dsl::tenant_id
                .eq(tenant_id)
                .and(dsl::org_id.is_null())
                .and(dsl::merchant_id.is_null())
                .and(dsl::profile_id.is_null()))
            .boxed(),
            ThemeLineage::Organization { tenant_id, org_id } => (dsl::tenant_id
                .eq(tenant_id)
                .and(dsl::org_id.eq(org_id))
                .and(dsl::merchant_id.is_null())
                .and(dsl::profile_id.is_null()))
            .boxed(),
            ThemeLineage::Merchant {
                tenant_id,
                org_id,
                merchant_id,
            } => (dsl::tenant_id
                .eq(tenant_id)
                .and(dsl::org_id.eq(org_id))
                .and(dsl::merchant_id.eq(merchant_id))
                .and(dsl::profile_id.is_null()))
            .boxed(),
            ThemeLineage::Profile {
                tenant_id,
                org_id,
                merchant_id,
                profile_id,
            } => (dsl::tenant_id
                .eq(tenant_id)
                .and(dsl::org_id.eq(org_id))
                .and(dsl::merchant_id.eq(merchant_id))
                .and(dsl::profile_id.eq(profile_id)))
            .boxed(),
        }
    }

    /// Matches all themes that belong to the specified hierarchy level or below
    fn lineage_hierarchy_filter(lineage: ThemeLineage) -> BoxedPred<<Self as HasTable>::Table> {
        match lineage {
            ThemeLineage::Tenant { tenant_id } => (dsl::tenant_id.eq(tenant_id)).boxed(),
            ThemeLineage::Organization { tenant_id, org_id } => {
                (dsl::tenant_id.eq(tenant_id).and(dsl::org_id.eq(org_id))).boxed()
            }
            ThemeLineage::Merchant {
                tenant_id,
                org_id,
                merchant_id,
            } => (dsl::tenant_id
                .eq(tenant_id)
                .and(dsl::org_id.eq(org_id))
                .and(dsl::merchant_id.eq(merchant_id)))
            .boxed(),
            ThemeLineage::Profile {
                tenant_id,
                org_id,
                merchant_id,
                profile_id,
            } => (dsl::tenant_id
                .eq(tenant_id)
                .and(dsl::org_id.eq(org_id))
                .and(dsl::merchant_id.eq(merchant_id))
                .and(dsl::profile_id.eq(profile_id)))
            .boxed(),
        }
    }

    pub async fn find_by_theme_id(
        conn: &DatabaseConnectionWithContext<'_>,
        theme_id: String,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::theme_id.eq(theme_id),
        )
        .await
    }

    pub async fn find_most_specific_theme_in_lineage(
        conn: &DatabaseConnectionWithContext<'_>,
        lineage: ThemeLineage,
    ) -> StorageResult<Self> {
        Self::list_at_and_above_lineage(conn, lineage)
            .await?
            .into_iter()
            .min_by_key(|theme| theme.entity_type)
            .ok_or(report!(DatabaseError::NotFound))
    }

    pub async fn list_at_and_above_lineage(
        conn: &DatabaseConnectionWithContext<'_>,
        lineage: ThemeLineage,
    ) -> StorageResult<Vec<Self>> {
        // A lineage is always among its own same-and-higher lineages, so there is at least one.
        let Some(predicate) = lineage
            .get_same_and_higher_lineages()
            .into_iter()
            .map(Self::lineage_filter)
            .reduce(|matched, lineage| matched.or(lineage).boxed())
        else {
            return Ok(Vec::new());
        };
        Self::list(conn, predicate).await
    }

    pub async fn find_by_lineage(
        conn: &DatabaseConnectionWithContext<'_>,
        lineage: ThemeLineage,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            Self::lineage_filter(lineage),
        )
        .await
    }

    pub async fn update_by_theme_id(
        conn: &DatabaseConnectionWithContext<'_>,
        theme_id: String,
        update: ThemeUpdate,
    ) -> StorageResult<Self> {
        let update_internal: ThemeUpdateInternal = update.into();

        let predicate = dsl::theme_id.eq(theme_id);
        generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(conn, predicate, update_internal)
        .await
    }

    pub async fn delete_by_theme_id_and_lineage(
        conn: &DatabaseConnectionWithContext<'_>,
        theme_id: String,
        lineage: ThemeLineage,
    ) -> StorageResult<Self> {
        generics::generic_delete_one_with_result::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::theme_id
                .eq(theme_id)
                .and(Self::lineage_filter(lineage)),
        )
        .await
    }
    pub async fn delete_by_theme_id(
        conn: &DatabaseConnectionWithContext<'_>,
        theme_id: String,
    ) -> StorageResult<Self> {
        generics::generic_delete_one_with_result::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::theme_id.eq(theme_id),
        )
        .await
    }
    /// Finds all themes that match the specified lineage hierarchy.
    pub async fn find_all_by_lineage_hierarchy(
        conn: &DatabaseConnectionWithContext<'_>,
        lineage: ThemeLineage,
    ) -> StorageResult<Vec<Self>> {
        Self::list(conn, Self::lineage_hierarchy_filter(lineage)).await
    }

    async fn list(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: BoxedPred<<Self as HasTable>::Table>,
    ) -> StorageResult<Vec<Self>> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return crate::mongo::exec::filter(
                conn,
                mongo,
                "themes",
                predicate.mongo_filter(),
                None,
                None,
                None,
            )
            .await;
        }
        #[cfg(feature = "postgres")]
        {
            let query = crate::list::into_boxed_list(
                <Self as HasTable>::table().filter(predicate.into_pg()),
            );

            match conn
                .track_get_results::<Self, _, _>(DatabaseOperation::Filter, query)
                .await
            {
                Ok(themes) => Ok(themes),
                Err(err) => match err {
                    DieselError::NotFound => {
                        Err(report!(err)).change_context(DatabaseError::NotFound)
                    }
                    _ => Err(report!(err)).change_context(DatabaseError::Others),
                },
            }
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}
