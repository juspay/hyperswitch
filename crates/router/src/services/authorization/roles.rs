use std::collections::HashSet;

use common_enums::{EntityType, MerchantProductType, PermissionGroup, Resource, RoleScope};
use common_utils::{errors::CustomResult, id_type};

use super::{permission_groups::PermissionGroupExt, permissions::Permission};
use crate::{core::errors, routes::SessionState};

pub mod predefined_roles;

#[derive(Clone, serde::Serialize, serde::Deserialize, Debug)]
pub struct RoleInfo {
    role_id: String,
    role_name: String,
    groups: Vec<PermissionGroup>,
    scope: RoleScope,
    entity_type: EntityType,
    is_invitable: bool,
    is_deletable: bool,
    is_updatable: bool,
    is_internal: bool,
    product_type_filter: Option<MerchantProductType>,
}

impl RoleInfo {
    pub fn get_role_id(&self) -> &str {
        &self.role_id
    }

    pub fn get_role_name(&self) -> &str {
        &self.role_name
    }

    pub fn get_permission_groups(&self) -> Vec<PermissionGroup> {
        self.groups
            .iter()
            .flat_map(|group| group.accessible_groups())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn get_scope(&self) -> RoleScope {
        self.scope
    }

    pub fn get_entity_type(&self) -> EntityType {
        self.entity_type
    }

    pub fn is_invitable(&self) -> bool {
        self.is_invitable
    }

    pub fn is_deletable(&self) -> bool {
        self.is_deletable
    }

    pub fn is_internal(&self) -> bool {
        self.is_internal
    }

    pub fn is_updatable(&self) -> bool {
        self.is_updatable
    }

    pub fn get_product_type_filter(&self) -> Option<MerchantProductType> {
        match self.entity_type {
            EntityType::Organization | EntityType::Tenant => None,
            EntityType::Merchant | EntityType::Profile => Some(
                self.product_type_filter
                    .unwrap_or(MerchantProductType::Orchestration),
            ),
        }
    }

    pub fn get_resources_set(&self) -> HashSet<Resource> {
        self.get_permission_groups()
            .iter()
            .flat_map(|group| group.resources())
            .collect()
    }

    pub fn check_permission_exists(&self, required_permission: Permission) -> bool {
        required_permission.entity_type() <= self.entity_type
            && self.get_permission_groups().iter().any(|group| {
                required_permission.scope() <= group.scope()
                    && group.resources().contains(&required_permission.resource())
            })
    }

    pub fn from_predefined_roles(role_id: &str) -> Option<Self> {
        predefined_roles::PREDEFINED_ROLES.get(role_id).cloned()
    }

    pub async fn from_role_id_in_lineage(
        state: &SessionState,
        role_id: &str,
        merchant_id: &id_type::MerchantId,
        org_id: &id_type::OrganizationId,
        profile_id: &id_type::ProfileId,
        tenant_id: &id_type::TenantId,
    ) -> CustomResult<Self, errors::StorageError> {
        if let Some(role) = predefined_roles::PREDEFINED_ROLES.get(role_id) {
            Ok(role.clone())
        } else {
            state
                .global_store
                .find_role_by_role_id_in_lineage(
                    role_id,
                    merchant_id,
                    org_id,
                    profile_id,
                    tenant_id,
                )
                .await
                .map(Self::from)
        }
    }

    // TODO: To evaluate whether we can omit org_id and tenant_id for this function
    pub async fn from_role_id_org_id_tenant_id(
        state: &SessionState,
        role_id: &str,
        org_id: &id_type::OrganizationId,
        tenant_id: &id_type::TenantId,
    ) -> CustomResult<Self, errors::StorageError> {
        if let Some(role) = predefined_roles::PREDEFINED_ROLES.get(role_id) {
            Ok(role.clone())
        } else {
            state
                .global_store
                .find_by_role_id_org_id_tenant_id(role_id, org_id, tenant_id)
                .await
                .map(Self::from)
        }
    }
}

impl From<diesel_models::role::Role> for RoleInfo {
    fn from(role: diesel_models::role::Role) -> Self {
        Self {
            role_id: role.role_id,
            role_name: role.role_name,
            groups: role.groups,
            scope: role.scope,
            entity_type: role.entity_type,
            is_invitable: true,
            is_deletable: true,
            is_updatable: true,
            is_internal: false,
            product_type_filter: role.merchant_product_type,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authorization::permission_groups::ParentGroupExt;

    fn role_with_group(group: PermissionGroup) -> RoleInfo {
        RoleInfo {
            role_id: "custom_recon_role".to_string(),
            role_name: "Custom recon role".to_string(),
            groups: vec![group],
            scope: RoleScope::Organization,
            entity_type: EntityType::Profile,
            is_invitable: true,
            is_deletable: true,
            is_updatable: true,
            is_internal: false,
            product_type_filter: Some(MerchantProductType::Recon),
        }
    }

    #[test]
    fn recon_linking_and_flow_groups_keep_write_access_separate() {
        for (group, linking_write, flow_write) in [
            (PermissionGroup::ReconLinkingView, false, false),
            (PermissionGroup::ReconLinkingManage, true, false),
            (PermissionGroup::ReconFlowsView, false, false),
            (PermissionGroup::ReconFlowsManage, false, true),
        ] {
            let role = role_with_group(group);
            assert!(role.check_permission_exists(Permission::ProfileReconLinkingRead));
            assert_eq!(
                role.check_permission_exists(Permission::ProfileReconFlowRead),
                matches!(
                    group,
                    PermissionGroup::ReconFlowsView | PermissionGroup::ReconFlowsManage
                )
            );
            assert_eq!(
                role.check_permission_exists(Permission::ProfileReconLinkingWrite),
                linking_write
            );
            assert_eq!(
                role.check_permission_exists(Permission::ProfileReconFlowWrite),
                flow_write
            );
            assert!(role.check_permission_exists(Permission::ProfileReconRuleRead));
            assert!(role.check_permission_exists(Permission::ProfileReconTransactionRead));
            assert!(!role.check_permission_exists(Permission::ProfileReconRuleWrite));
            assert!(!role.check_permission_exists(Permission::ProfileReconTransactionWrite));
            assert!(!role.check_permission_exists(Permission::ProfileAccountWrite));
            assert!(!group.is_internal_permission_group());
            assert_eq!(
                group.get_role_product_category(),
                crate::db::domain::role::RoleProductCategory::Recon
            );
            assert_eq!(group.parent().resources(), group.resources());
        }
    }

    #[test]
    fn existing_custom_groups_do_not_implicitly_gain_linking_or_flow_access() {
        for group in [
            PermissionGroup::ReconRulesManage,
            PermissionGroup::ReconTransactionsManage,
        ] {
            let role = role_with_group(group);
            assert!(!role.check_permission_exists(Permission::ProfileReconLinkingRead));
            assert!(!role.check_permission_exists(Permission::ProfileReconFlowRead));
        }
    }

    #[test]
    fn predefined_recon_roles_receive_linking_and_flow_access_without_escalation() {
        for role in predefined_roles::PREDEFINED_ROLES.values() {
            let groups = role.get_permission_groups();
            let has_recon_access = groups.contains(&PermissionGroup::ReconRulesView);
            let manages_rules = groups.contains(&PermissionGroup::ReconRulesManage);
            for permission in [
                Permission::ProfileReconLinkingRead,
                Permission::ProfileReconFlowRead,
            ] {
                assert_eq!(
                    role.check_permission_exists(permission),
                    has_recon_access,
                    "{}: {permission}",
                    role.role_id
                );
            }
            for permission in [
                Permission::ProfileReconLinkingWrite,
                Permission::ProfileReconFlowWrite,
            ] {
                assert_eq!(
                    role.check_permission_exists(permission),
                    manages_rules,
                    "{}: {permission}",
                    role.role_id
                );
            }
        }
    }
}
