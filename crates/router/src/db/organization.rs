use common_utils::{errors::CustomResult, id_type};
use diesel_models::{organization as storage, organization::OrganizationBridge};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::report;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use router_env::instrument;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use storage_impl::DatabaseStore;
#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    feature = "accounts_cache"
))]
use storage_impl::{redis::cache, redis::cache::CacheKind};

use crate::core::errors;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::services::Store;

#[router_derive::track_async_interface]
#[async_trait::async_trait]
pub trait OrganizationInterface {
    async fn insert_organization(
        &self,
        organization: storage::OrganizationNew,
    ) -> CustomResult<storage::Organization, errors::StorageError>;

    async fn find_organization_by_org_id(
        &self,
        org_id: &id_type::OrganizationId,
    ) -> CustomResult<storage::Organization, errors::StorageError>;

    async fn update_organization_by_org_id(
        &self,
        org_id: &id_type::OrganizationId,
        update: storage::OrganizationUpdate,
    ) -> CustomResult<storage::Organization, errors::StorageError>;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl OrganizationInterface for Store {
    #[instrument(skip_all)]
    async fn insert_organization(
        &self,
        organization: storage::OrganizationNew,
    ) -> CustomResult<storage::Organization, errors::StorageError> {
        let conn = self.pg_accounts_connection_write().await?;
        organization
            .insert(&conn)
            .await
            .map_err(|error| report!(errors::StorageError::from(error)))
    }

    #[instrument(skip_all)]
    async fn find_organization_by_org_id(
        &self,
        org_id: &id_type::OrganizationId,
    ) -> CustomResult<storage::Organization, errors::StorageError> {
        let find_call = || async {
            let conn = self.pg_accounts_connection_read().await?;
            storage::Organization::find_by_org_id(&conn, org_id.to_owned())
                .await
                .map_err(|error| report!(errors::StorageError::from(error)))
        };

        #[cfg(not(feature = "accounts_cache"))]
        {
            find_call().await
        }

        #[cfg(feature = "accounts_cache")]
        {
            Box::pin(cache::get_or_populate_in_memory_redis(
                self,
                org_id.get_string_repr(),
                find_call(),
                cache::CacheId::Accounts,
            ))
            .await
        }
    }

    #[instrument(skip_all)]
    async fn update_organization_by_org_id(
        &self,
        org_id: &id_type::OrganizationId,
        update: storage::OrganizationUpdate,
    ) -> CustomResult<storage::Organization, errors::StorageError> {
        let conn = self.pg_accounts_connection_write().await?;
        let update_call = || async {
            storage::Organization::update_by_org_id(&conn, org_id.to_owned(), update)
                .await
                .map_err(|error| report!(errors::StorageError::from(error)))
        };

        #[cfg(not(feature = "accounts_cache"))]
        {
            update_call().await
        }

        #[cfg(feature = "accounts_cache")]
        {
            cache::publish_and_redact(
                self,
                CacheKind::Accounts(org_id.get_string_repr().into()),
                update_call,
            )
            .await
        }
    }
}

#[async_trait::async_trait]
impl OrganizationInterface for super::MockDb {
    async fn insert_organization(
        &self,
        organization: storage::OrganizationNew,
    ) -> CustomResult<storage::Organization, errors::StorageError> {
        let mut organizations = self.organizations.lock().await;

        if organizations
            .iter()
            .any(|org| org.get_organization_id() == organization.get_organization_id())
        {
            Err(errors::StorageError::DuplicateValue {
                entity: "org_id",
                key: None,
            })?
        }
        let org = storage::Organization::new(organization);
        organizations.push(org.clone());
        Ok(org)
    }

    async fn find_organization_by_org_id(
        &self,
        org_id: &id_type::OrganizationId,
    ) -> CustomResult<storage::Organization, errors::StorageError> {
        let organizations = self.organizations.lock().await;

        organizations
            .iter()
            .find(|org| org.get_organization_id() == *org_id)
            .cloned()
            .ok_or(
                errors::StorageError::ValueNotFound(format!(
                    "No organization available for org_id = {org_id:?}",
                ))
                .into(),
            )
    }

    async fn update_organization_by_org_id(
        &self,
        org_id: &id_type::OrganizationId,
        update: storage::OrganizationUpdate,
    ) -> CustomResult<storage::Organization, errors::StorageError> {
        let mut organizations = self.organizations.lock().await;

        organizations
            .iter_mut()
            .find(|org| org.get_organization_id() == *org_id)
            .map(|org| match &update {
                storage::OrganizationUpdate::Update {
                    organization_name,
                    organization_details,
                    metadata,
                } => {
                    organization_name
                        .as_ref()
                        .map(|org_name| org.set_organization_name(org_name.to_owned()));
                    organization_details.clone_into(&mut org.organization_details);
                    metadata.clone_into(&mut org.metadata);
                    org
                }
                storage::OrganizationUpdate::ConvertToPlatform => {
                    org.organization_type = Some(common_enums::OrganizationType::Platform);
                    org
                }
                storage::OrganizationUpdate::UpdatePlatformMerchant {
                    platform_merchant_id,
                } => {
                    org.platform_merchant_id = Some(platform_merchant_id.clone());
                    org
                }
            })
            .ok_or(
                errors::StorageError::ValueNotFound(format!(
                    "No organization available for org_id = {org_id:?}",
                ))
                .into(),
            )
            .cloned()
    }
}
