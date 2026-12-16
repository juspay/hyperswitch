use common_utils::events::{ApiEventMetric, ApiEventsType};

use crate::user_role::{
    role::{
        CreateRoleV2Request, GetParentGroupsInfoQueryParams, GetRoleRequest, GroupsAndResources,
        ListRolesAtEntityLevelRequest, ListRolesQueryParams, ListRolesResponse,
        ParentGroupInfoRequest, RoleInfoResponseNew, RoleInfoResponseWithParentsGroup,
        RoleInfoWithParents,
    },
    DeleteUserRoleRequest, DeleteUserRoleResponse, ListUsersInEntityRequest, UpdateUserRoleRequest,
};

common_utils::impl_api_event_type!(
    Miscellaneous,
    (
        GetRoleRequest,
        GetParentGroupsInfoQueryParams,
        UpdateUserRoleRequest,
        DeleteUserRoleRequest,
        DeleteUserRoleResponse,
        CreateRoleV2Request,
        ListRolesAtEntityLevelRequest,
        RoleInfoResponseNew,
        ListUsersInEntityRequest,
        ListRolesQueryParams,
        GroupsAndResources,
        RoleInfoWithParents,
        ParentGroupInfoRequest,
        RoleInfoResponseWithParentsGroup,
        ListRolesResponse
    )
);
