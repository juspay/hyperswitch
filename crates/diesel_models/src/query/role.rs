use common_enums::EntityType;
use common_utils::id_type;
#[cfg(feature = "postgres")]
use diesel::{result::Error as DieselError, QueryDsl};
#[cfg(feature = "postgres")]
use error_stack::report;
#[cfg(feature = "postgres")]
use error_stack::ResultExt;
use strum::IntoEnumIterator;

use crate::{
    backend::{schema::roles::dsl, BoxedPred, HasTable, Predicate},
    enums::RoleScope,
    errors,
    query::generics,
    role::*,
    DatabaseConnectionWithContext, StorageResult,
};

impl RoleNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Role> {
        generics::generic_insert(conn, self).await
    }
}

impl Role {
    fn get_entity_list(
        current_entity: EntityType,
        is_lineage_data_required: bool,
    ) -> Vec<EntityType> {
        is_lineage_data_required
            .then(|| {
                EntityType::iter()
                    .filter(|variant| *variant <= current_entity)
                    .collect()
            })
            .unwrap_or(vec![current_entity])
    }

    pub async fn find_by_role_id(
        conn: &DatabaseConnectionWithContext<'_>,
        role_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::role_id.eq(role_id.to_owned()),
        )
        .await
    }

    pub async fn find_by_role_id_in_lineage(
        conn: &DatabaseConnectionWithContext<'_>,
        role_id: &str,
        merchant_id: &id_type::MerchantId,
        org_id: &id_type::OrganizationId,
        profile_id: &id_type::ProfileId,
        tenant_id: &id_type::TenantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::role_id
                .eq(role_id.to_owned())
                .and(dsl::tenant_id.eq(tenant_id.to_owned()))
                .and(dsl::org_id.eq(org_id.to_owned()))
                .and(
                    dsl::scope
                        .eq(RoleScope::Organization)
                        .or(dsl::merchant_id
                            .eq(merchant_id.to_owned())
                            .and(dsl::scope.eq(RoleScope::Merchant)))
                        .or(dsl::profile_id
                            .eq(profile_id.to_owned())
                            .and(dsl::scope.eq(RoleScope::Profile))),
                ),
        )
        .await
    }

    pub async fn find_by_role_id_org_id_tenant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        role_id: &str,
        org_id: &id_type::OrganizationId,
        tenant_id: &id_type::TenantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::role_id
                .eq(role_id.to_owned())
                .and(dsl::tenant_id.eq(tenant_id.to_owned()))
                .and(dsl::org_id.eq(org_id.to_owned())),
        )
        .await
    }

    pub async fn update_by_role_id(
        conn: &DatabaseConnectionWithContext<'_>,
        role_id: &str,
        role_update: RoleUpdate,
    ) -> StorageResult<Self> {
        generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            dsl::role_id.eq(role_id.to_owned()),
            RoleUpdateInternal::from(role_update),
        )
        .await
    }

    pub async fn delete_by_role_id(
        conn: &DatabaseConnectionWithContext<'_>,
        role_id: &str,
    ) -> StorageResult<Self> {
        generics::generic_delete_one_with_result::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::role_id.eq(role_id.to_owned()),
        )
        .await
    }

    //TODO: Remove once generic_list_roles_by_entity_type is stable
    pub async fn generic_roles_list_for_org(
        conn: &DatabaseConnectionWithContext<'_>,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
        merchant_id: Option<id_type::MerchantId>,
        entity_type: Option<EntityType>,
        limit: Option<u32>,
    ) -> StorageResult<Vec<Self>> {
        let mut predicate = dsl::tenant_id
            .eq(tenant_id)
            .and(dsl::org_id.eq(org_id))
            .boxed();

        if let Some(merchant_id) = merchant_id {
            predicate = predicate
                .and(
                    (dsl::merchant_id
                        .eq(merchant_id)
                        .and(dsl::scope.eq(RoleScope::Merchant)))
                    .or(dsl::scope.eq(RoleScope::Organization)),
                )
                .boxed();
        }

        if let Some(entity_type) = entity_type {
            predicate = predicate.and(dsl::entity_type.eq(entity_type)).boxed();
        }

        Self::list(conn, predicate, limit)
            .await
            .map_err(|err| match err.current_context() {
                errors::DatabaseError::NotFound => err,
                _ => err.change_context(errors::DatabaseError::Others),
            })
    }

    pub async fn generic_list_roles_by_entity_type(
        conn: &DatabaseConnectionWithContext<'_>,
        payload: ListRolesByEntityPayload,
        is_lineage_data_required: bool,
        tenant_id: id_type::TenantId,
        org_id: id_type::OrganizationId,
    ) -> StorageResult<Vec<Self>> {
        let tenant_and_org = dsl::tenant_id.eq(tenant_id).and(dsl::org_id.eq(org_id));

        let predicate = match payload {
            ListRolesByEntityPayload::Organization => {
                let entity_in_vec =
                    Self::get_entity_list(EntityType::Organization, is_lineage_data_required);
                tenant_and_org
                    .and(dsl::entity_type.eq_any(entity_in_vec))
                    .boxed()
            }

            ListRolesByEntityPayload::Merchant(merchant_id) => {
                let entity_in_vec =
                    Self::get_entity_list(EntityType::Merchant, is_lineage_data_required);
                tenant_and_org
                    .and(
                        dsl::scope
                            .eq(RoleScope::Organization)
                            .or(dsl::merchant_id.eq(merchant_id)),
                    )
                    .and(dsl::entity_type.eq_any(entity_in_vec))
                    .boxed()
            }

            ListRolesByEntityPayload::Profile(merchant_id, profile_id) => {
                let entity_in_vec =
                    Self::get_entity_list(EntityType::Profile, is_lineage_data_required);
                tenant_and_org
                    .and(
                        dsl::scope
                            .eq(RoleScope::Organization)
                            .or(dsl::scope
                                .eq(RoleScope::Merchant)
                                .and(dsl::merchant_id.eq(merchant_id.clone())))
                            .or(dsl::profile_id.eq(profile_id)),
                    )
                    .and(dsl::entity_type.eq_any(entity_in_vec))
                    .boxed()
            }
        };

        Self::list(conn, predicate, None)
            .await
            .map_err(|err| err.change_context(errors::DatabaseError::Others))
    }

    /// Up to `limit` roles matching `predicate`, in no particular order.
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
                "roles",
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
