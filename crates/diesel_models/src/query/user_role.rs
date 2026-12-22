use common_enums::EntityType;
use common_utils::id_type;
#[cfg(feature = "postgres")]
use diesel::{result::Error as DieselError, QueryDsl};
#[cfg(feature = "postgres")]
use error_stack::{report, ResultExt};

#[cfg(feature = "postgres")]
use crate::errors;
use crate::{
    backend::{schema::user_roles::dsl, BoxedPred, HasTable, Predicate},
    enums::{UserRoleVersion, UserStatus},
    query::generics,
    user_role::*,
    DatabaseConnectionWithContext, StorageResult,
};

impl UserRoleNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<UserRole> {
        generics::generic_insert(conn, self).await
    }
}

impl UserRole {
    fn check_user_in_lineage(
        tenant_id: id_type::TenantId,
        org_id: Option<id_type::OrganizationId>,
        merchant_id: Option<id_type::MerchantId>,
        profile_id: Option<id_type::ProfileId>,
    ) -> BoxedPred<<Self as HasTable>::Table> {
        // Checking in user roles, for a user in token hierarchy, only one of the relations will be true:
        // either tenant level, org level, merchant level, or profile level
        // Tenant-level: (tenant_id = ? && org_id = null && merchant_id = null && profile_id = null)
        // Org-level: (org_id = ? && merchant_id = null && profile_id = null)
        // Merchant-level: (org_id = ? && merchant_id = ? && profile_id = null)
        // Profile-level: (org_id = ? && merchant_id = ? && profile_id = ?)
        (
            // Tenant-level condition
            dsl::tenant_id
                .eq(tenant_id.clone())
                .and(dsl::org_id.is_null())
                .and(dsl::merchant_id.is_null())
                .and(dsl::profile_id.is_null())
                .or(
                    // Org-level condition
                    dsl::tenant_id
                        .eq(tenant_id.clone())
                        .and(dsl::org_id.eq(org_id.clone()))
                        .and(dsl::merchant_id.is_null())
                        .and(dsl::profile_id.is_null()),
                )
                .or(
                    // Merchant-level condition
                    dsl::tenant_id
                        .eq(tenant_id.clone())
                        .and(dsl::org_id.eq(org_id.clone()))
                        .and(dsl::merchant_id.eq(merchant_id.clone()))
                        .and(dsl::profile_id.is_null()),
                )
                .or(
                    // Profile-level condition
                    dsl::tenant_id
                        .eq(tenant_id)
                        .and(dsl::org_id.eq(org_id))
                        .and(dsl::merchant_id.eq(merchant_id))
                        .and(dsl::profile_id.eq(profile_id)),
                )
        )
        .boxed()
    }

    pub async fn find_by_user_id_tenant_id_org_id_merchant_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: String,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
        merchant_id: id_type::MerchantId,
        profile_id: id_type::ProfileId,
        version: UserRoleVersion,
    ) -> StorageResult<Self> {
        let check_lineage = Self::check_user_in_lineage(
            tenant_id,
            Some(org_id),
            Some(merchant_id),
            Some(profile_id),
        );

        let predicate = dsl::user_id
            .eq(user_id)
            .and(check_lineage)
            .and(dsl::version.eq(version));

        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(conn, predicate).await
    }

    fn check_user_in_lineage_with_entity_type(
        tenant_id: id_type::TenantId,
        org_id: Option<id_type::OrganizationId>,
        merchant_id: Option<id_type::MerchantId>,
        profile_id: Option<id_type::ProfileId>,
    ) -> BoxedPred<<Self as HasTable>::Table> {
        // Checking in user roles, for a user in token hierarchy, only one of the relations will be true:
        // either tenant level, org level, merchant level, or profile level
        // Tenant-level: (tenant_id = ? && org_id = null && merchant_id = null && profile_id = null)
        // Org-level: (org_id = ? && entity_type = organization)
        // Merchant-level: (org_id = ? && merchant_id = ? && entity_id = merchant)
        // Profile-level: (org_id = ? && merchant_id = ? && profile_id = ? && entity_type = profile)
        (
            // Tenant-level condition
            dsl::tenant_id
                .eq(tenant_id.clone())
                .and(dsl::entity_type.eq(EntityType::Tenant))
                .or(
                    // Org-level condition
                    dsl::tenant_id
                        .eq(tenant_id.clone())
                        .and(dsl::org_id.eq(org_id.clone()))
                        .and(dsl::entity_type.eq(EntityType::Organization)),
                )
                .or(
                    // Merchant-level condition
                    dsl::tenant_id
                        .eq(tenant_id.clone())
                        .and(dsl::org_id.eq(org_id.clone()))
                        .and(dsl::merchant_id.eq(merchant_id.clone()))
                        .and(dsl::entity_type.eq(EntityType::Merchant)),
                )
                .or(
                    // Profile-level condition
                    dsl::tenant_id
                        .eq(tenant_id)
                        .and(dsl::org_id.eq(org_id))
                        .and(dsl::merchant_id.eq(merchant_id))
                        .and(dsl::profile_id.eq(profile_id))
                        .and(dsl::entity_type.eq(EntityType::Profile)),
                )
        )
        .boxed()
    }

    pub async fn find_by_user_id_tenant_id_org_id_merchant_id_profile_id_with_entity_type(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: String,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
        merchant_id: id_type::MerchantId,
        profile_id: id_type::ProfileId,
        version: UserRoleVersion,
    ) -> StorageResult<Self> {
        let check_lineage = Self::check_user_in_lineage_with_entity_type(
            tenant_id,
            Some(org_id),
            Some(merchant_id),
            Some(profile_id),
        );

        let predicate = dsl::user_id
            .eq(user_id)
            .and(check_lineage)
            .and(dsl::version.eq(version));

        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(conn, predicate).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_by_user_id_tenant_id_org_id_merchant_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: String,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
        merchant_id: Option<id_type::MerchantId>,
        profile_id: Option<id_type::ProfileId>,
        update: UserRoleUpdate,
        version: UserRoleVersion,
    ) -> StorageResult<Self> {
        let check_lineage = dsl::tenant_id
            .eq(tenant_id.clone())
            .and(dsl::org_id.is_null())
            .and(dsl::merchant_id.is_null())
            .and(dsl::profile_id.is_null())
            .or(
                // Org-level condition
                dsl::tenant_id
                    .eq(tenant_id.clone())
                    .and(dsl::org_id.eq(org_id.clone()))
                    .and(dsl::merchant_id.is_null())
                    .and(dsl::profile_id.is_null()),
            )
            .or(
                // Merchant-level condition
                dsl::tenant_id
                    .eq(tenant_id.clone())
                    .and(dsl::org_id.eq(org_id.clone()))
                    .and(dsl::merchant_id.eq(merchant_id.clone()))
                    .and(dsl::profile_id.is_null()),
            )
            .or(
                // Profile-level condition
                dsl::tenant_id
                    .eq(tenant_id)
                    .and(dsl::org_id.eq(org_id))
                    .and(dsl::merchant_id.eq(merchant_id))
                    .and(dsl::profile_id.eq(profile_id)),
            );

        let predicate = dsl::user_id
            .eq(user_id)
            .and(check_lineage)
            .and(dsl::version.eq(version));

        generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            UserRoleUpdateInternal,
            _,
            _,
        >(conn, predicate, update.into())
        .await
    }

    pub async fn delete_by_user_id_tenant_id_org_id_merchant_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: String,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
        merchant_id: id_type::MerchantId,
        profile_id: id_type::ProfileId,
        version: UserRoleVersion,
    ) -> StorageResult<Self> {
        let check_lineage = Self::check_user_in_lineage(
            tenant_id,
            Some(org_id),
            Some(merchant_id),
            Some(profile_id),
        );

        let predicate = dsl::user_id
            .eq(user_id)
            .and(check_lineage)
            .and(dsl::version.eq(version));

        generics::generic_delete_one_with_result::<<Self as HasTable>::Table, _, _>(conn, predicate)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn generic_user_roles_list_for_user(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: String,
        tenant_id: id_type::TenantId,
        org_id: Option<id_type::OrganizationId>,
        merchant_id: Option<id_type::MerchantId>,
        profile_id: Option<id_type::ProfileId>,
        entity_id: Option<String>,
        status: Option<UserStatus>,
        version: Option<UserRoleVersion>,
        limit: Option<u32>,
    ) -> StorageResult<Vec<Self>> {
        let mut predicate = dsl::user_id
            .eq(user_id)
            .and(dsl::tenant_id.eq(tenant_id))
            .boxed();

        if let Some(org_id) = org_id {
            predicate = predicate.and(dsl::org_id.eq(org_id)).boxed();
        }

        if let Some(merchant_id) = merchant_id {
            predicate = predicate.and(dsl::merchant_id.eq(merchant_id)).boxed();
        }

        if let Some(profile_id) = profile_id {
            predicate = predicate.and(dsl::profile_id.eq(profile_id)).boxed();
        }

        if let Some(entity_id) = entity_id {
            predicate = predicate.and(dsl::entity_id.eq(entity_id)).boxed();
        }

        if let Some(version) = version {
            predicate = predicate.and(dsl::version.eq(version)).boxed();
        }

        if let Some(status) = status {
            predicate = predicate.and(dsl::status.eq(status)).boxed();
        }

        Self::list(conn, predicate, limit).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn generic_user_roles_list_for_org_and_extra(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: Option<String>,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
        merchant_id: Option<id_type::MerchantId>,
        profile_id: Option<id_type::ProfileId>,
        entity_type: Option<EntityType>,
        version: Option<UserRoleVersion>,
        limit: Option<u32>,
    ) -> StorageResult<Vec<Self>> {
        let mut predicate = dsl::org_id
            .eq(org_id)
            .and(dsl::tenant_id.eq(tenant_id))
            .boxed();

        if let Some(user_id) = user_id {
            predicate = predicate.and(dsl::user_id.eq(user_id)).boxed();
        }

        if let Some(merchant_id) = merchant_id {
            predicate = predicate.and(dsl::merchant_id.eq(merchant_id)).boxed();
        }

        if let Some(profile_id) = profile_id {
            predicate = predicate.and(dsl::profile_id.eq(profile_id)).boxed();
        }

        if let Some(entity_type) = entity_type {
            predicate = predicate.and(dsl::entity_type.eq(entity_type)).boxed();
        }

        if let Some(version) = version {
            predicate = predicate.and(dsl::version.eq(version)).boxed();
        }

        Self::list(conn, predicate, limit).await
    }

    pub async fn list_user_roles_by_user_id_across_tenants(
        conn: &DatabaseConnectionWithContext<'_>,
        user_id: String,
        limit: Option<u32>,
    ) -> StorageResult<Vec<Self>> {
        Self::list(conn, dsl::user_id.eq(user_id).boxed(), limit).await
    }

    /// Up to `limit` user roles matching `predicate`, in no particular order.
    async fn list(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: BoxedPred<<Self as HasTable>::Table>,
        limit: Option<u32>,
    ) -> StorageResult<Vec<Self>> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return crate::mongo::exec::filter(
                conn,
                mongo,
                "user_roles",
                predicate.mongo_filter(),
                limit.map(i64::from),
                None,
                None,
            )
            .await;
        }
        #[cfg(feature = "postgres")]
        {
            let mut query = crate::list::into_boxed_list(<Self as HasTable>::table())
                .filter(predicate.into_pg());
            if let Some(limit) = limit {
                query = query.limit(limit.into());
            }

            match conn
                .track_get_results::<Self, _, _>(
                    generics::db_metrics::DatabaseOperation::Filter,
                    query,
                )
                .await
            {
                Ok(value) => Ok(value),
                Err(err) => match err {
                    DieselError::NotFound => {
                        Err(report!(err)).change_context(errors::DatabaseError::NotFound)
                    }
                    _ => Err(report!(err)).change_context(errors::DatabaseError::Others),
                },
            }
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}
