#[cfg(feature = "v2")]
use common_enums::EntityType;
#[cfg(feature = "v2")]
use common_utils::fp_utils;
use common_utils::id_type;
#[cfg(feature = "v2")]
use error_stack::report;
use error_stack::ResultExt;
use redis_interface::RedisConnectionWithContext;
use router_env::logger;

use super::authentication::AuthToken;
use crate::{
    consts,
    core::errors::{ApiErrorResponse, RouterResult, StorageErrorExt},
    routes::app::SessionStateInfo,
};

#[cfg(feature = "olap")]
pub mod info;
pub mod permission_groups;
pub mod permissions;
pub mod roles;

pub async fn get_role_info<A>(state: &A, token: &AuthToken) -> RouterResult<roles::RoleInfo>
where
    A: SessionStateInfo + Sync,
{
    if let Some(role_info) = roles::predefined_roles::PREDEFINED_ROLES.get(token.role_id.as_str()) {
        return Ok(role_info.clone());
    }

    if let Ok(role_info) = get_role_info_from_cache(state, &token.role_id)
        .await
        .map_err(|e| logger::error!("Failed to get permissions from cache {e:?}"))
    {
        return Ok(role_info.clone());
    }

    let role_info = get_role_info_from_db(
        state,
        &token.role_id,
        &token.org_id,
        token
            .tenant_id
            .as_ref()
            .unwrap_or(&state.session_state().tenant.tenant_id),
    )
    .await?;

    let token_expiry =
        i64::try_from(token.exp).change_context(ApiErrorResponse::InternalServerError)?;
    let cache_ttl = token_expiry - common_utils::date_time::now_unix_timestamp();

    if cache_ttl > 0 {
        set_role_info_in_cache(state, &token.role_id, &role_info, cache_ttl)
            .await
            .map_err(|e| logger::error!("Failed to set role info in cache {e:?}"))
            .ok();
    }
    Ok(role_info)
}

async fn get_role_info_from_cache<A>(state: &A, role_id: &str) -> RouterResult<roles::RoleInfo>
where
    A: SessionStateInfo + Sync,
{
    let redis_conn = get_redis_connection_for_global_tenant(state)?;

    redis_conn
        .get_and_deserialize_key(&get_cache_key_from_role_id(role_id).into(), "RoleInfo")
        .await
        .change_context(ApiErrorResponse::GenericNotFoundError {
            message: "Role info not found in cache".to_string(),
        })
}

pub fn get_cache_key_from_role_id(role_id: &str) -> String {
    format!("{}{}", consts::ROLE_INFO_CACHE_PREFIX, role_id)
}

async fn get_role_info_from_db<A>(
    state: &A,
    role_id: &str,
    org_id: &id_type::OrganizationId,
    tenant_id: &id_type::TenantId,
) -> RouterResult<roles::RoleInfo>
where
    A: SessionStateInfo + Sync,
{
    state
        .session_state()
        .global_store
        .find_by_role_id_org_id_tenant_id(role_id, org_id, tenant_id)
        .await
        .map(roles::RoleInfo::from)
        .to_not_found_response(ApiErrorResponse::InvalidJwtToken)
}

pub async fn set_role_info_in_cache<A>(
    state: &A,
    role_id: &str,
    role_info: &roles::RoleInfo,
    expiry: i64,
) -> RouterResult<()>
where
    A: SessionStateInfo + Sync,
{
    let redis_conn = get_redis_connection_for_global_tenant(state)?;

    redis_conn
        .serialize_and_set_key_with_expiry(
            &get_cache_key_from_role_id(role_id).into(),
            role_info,
            expiry,
        )
        .await
        .change_context(ApiErrorResponse::InternalServerError)
}

pub fn check_permission(
    required_permission: permissions::Permission,
    role_info: &roles::RoleInfo,
) -> RouterResult<()> {
    role_info
        .check_permission_exists(required_permission)
        .then_some(())
        .ok_or(
            ApiErrorResponse::AccessForbidden {
                resource: required_permission.to_string(),
            }
            .into(),
        )
}

/// The v2 profile is chosen by request header. Roles above profile level may act on any profile of
/// the merchant, but a profile level role is limited to the profile its token was issued for.
#[cfg(feature = "v2")]
pub fn check_profile_access(
    role_info: &roles::RoleInfo,
    token_profile_id: &id_type::ProfileId,
    requested_profile_id: &id_type::ProfileId,
) -> RouterResult<()> {
    fp_utils::when(
        role_info.get_entity_type() == EntityType::Profile
            && token_profile_id != requested_profile_id,
        || {
            Err(report!(ApiErrorResponse::InvalidJwtToken))
                .attach_printable("Profile id in JWT does not match profile id in header")
        },
    )
}

pub fn check_tenant(
    token_tenant_id: Option<id_type::TenantId>,
    header_tenant_id: &id_type::TenantId,
) -> RouterResult<()> {
    if let Some(tenant_id) = token_tenant_id {
        if tenant_id != *header_tenant_id {
            return Err(ApiErrorResponse::InvalidJwtToken).attach_printable(format!(
                "Token tenant ID: '{}' does not match Header tenant ID: '{}'",
                tenant_id.get_string_repr().to_owned(),
                header_tenant_id.get_string_repr().to_owned()
            ));
        }
    }
    Ok(())
}

fn get_redis_connection_for_global_tenant<A: SessionStateInfo>(
    state: &A,
) -> RouterResult<RedisConnectionWithContext> {
    state
        .global_store()
        .get_redis_conn()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")
}

#[cfg(all(test, feature = "v2"))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::borrow::Cow;

    use super::*;

    fn is_allowed(
        role_id: &str,
        token_profile: &'static str,
        header_profile: &'static str,
    ) -> bool {
        let role_info = roles::RoleInfo::from_predefined_roles(role_id).unwrap();
        check_profile_access(
            &role_info,
            &id_type::ProfileId::try_from(Cow::from(token_profile)).unwrap(),
            &id_type::ProfileId::try_from(Cow::from(header_profile)).unwrap(),
        )
        .is_ok()
    }

    #[test]
    fn profile_roles_are_limited_to_their_own_profile() {
        for role_id in [
            consts::user_role::ROLE_ID_PROFILE_ADMIN,
            consts::user_role::ROLE_ID_PROFILE_VIEW_ONLY,
        ] {
            assert!(is_allowed(role_id, "pro_a", "pro_a"));
            assert!(!is_allowed(role_id, "pro_a", "pro_b"));
        }
    }

    #[test]
    fn roles_above_profile_can_select_any_profile() {
        for role_id in [
            consts::user_role::ROLE_ID_MERCHANT_VIEW_ONLY,
            common_utils::consts::ROLE_ID_ORGANIZATION_ADMIN,
        ] {
            assert!(is_allowed(role_id, "pro_a", "pro_b"));
        }
    }
}
