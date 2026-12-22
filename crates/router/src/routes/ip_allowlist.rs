//! APIs with which internal users read and change the IP restriction policy of merchant API keys,
//! for the merchant or organization named in the path. The user's token must be for that merchant
//! or organization; internal users can switch into any merchant to get one.

use actix_web::{web, HttpRequest, HttpResponse};
use api_models::ip_allowlist as ip_allowlist_api;
use common_utils::id_type;
use router_env::{instrument, Flow};

use super::{app::AppState, lock_utils};
use crate::{
    core::{api_locking, ip_allowlist},
    services::{api, authentication as auth, authorization::permissions::Permission},
};

#[instrument(skip_all, fields(flow = ?Flow::MerchantIpAllowlistRetrieve))]
pub async fn retrieve_merchant_ip_allowlist(
    state: web::Data<AppState>,
    req: HttpRequest,
    path: web::Path<id_type::MerchantId>,
) -> HttpResponse {
    let merchant_id = path.into_inner();
    Box::pin(api::server_wrap(
        Flow::MerchantIpAllowlistRetrieve,
        state,
        &req,
        merchant_id.clone(),
        |state, _: (), merchant_id, _| {
            ip_allowlist::retrieve_merchant_ip_allowlist(state, merchant_id)
        },
        &auth::JWTAuthMerchantFromRoute {
            merchant_id: merchant_id.clone(),
            required_permission: Permission::MerchantApiKeyIpAllowlistRead,
            allow_connected: true,
            allow_platform: true,
        },
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::MerchantIpAllowlistUpdate))]
pub async fn update_merchant_ip_allowlist(
    state: web::Data<AppState>,
    req: HttpRequest,
    path: web::Path<id_type::MerchantId>,
    json_payload: web::Json<ip_allowlist_api::IpAllowlistUpdateRequest>,
) -> HttpResponse {
    let merchant_id = path.into_inner();
    // Updates to one merchant's policy do not interleave.
    let lock_action = api_locking::LockAction::Hold {
        input: api_locking::LockingInput {
            unique_locking_key: format!("merchant_{}", merchant_id.get_string_repr()),
            api_identifier: lock_utils::ApiIdentifier::IpAllowlist,
            override_lock_retries: None,
        },
    };
    Box::pin(api::server_wrap(
        Flow::MerchantIpAllowlistUpdate,
        state,
        &req,
        json_payload.into_inner(),
        |state, _: (), request, _| {
            ip_allowlist::update_merchant_ip_allowlist(state, merchant_id.clone(), request)
        },
        &auth::JWTAuthMerchantFromRoute {
            merchant_id: merchant_id.clone(),
            required_permission: Permission::MerchantApiKeyIpAllowlistWrite,
            allow_connected: true,
            allow_platform: true,
        },
        lock_action,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::OrganizationIpAllowlistRetrieve))]
pub async fn retrieve_organization_ip_allowlist(
    state: web::Data<AppState>,
    req: HttpRequest,
    path: web::Path<id_type::OrganizationId>,
) -> HttpResponse {
    let organization_id = path.into_inner();
    Box::pin(api::server_wrap(
        Flow::OrganizationIpAllowlistRetrieve,
        state,
        &req,
        (),
        |state, _, _, _| {
            ip_allowlist::retrieve_organization_ip_allowlist(state, organization_id.clone())
        },
        &auth::JWTAuthOrganizationFromRoute {
            organization_id: organization_id.clone(),
            required_permission: Permission::MerchantApiKeyIpAllowlistRead,
        },
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

#[instrument(skip_all, fields(flow = ?Flow::OrganizationIpAllowlistUpdate))]
pub async fn update_organization_ip_allowlist(
    state: web::Data<AppState>,
    req: HttpRequest,
    path: web::Path<id_type::OrganizationId>,
    json_payload: web::Json<ip_allowlist_api::IpAllowlistUpdateRequest>,
) -> HttpResponse {
    let organization_id = path.into_inner();
    // Updates to one organization's policy do not interleave.
    let lock_action = api_locking::LockAction::Hold {
        input: api_locking::LockingInput {
            unique_locking_key: format!("organization_{}", organization_id.get_string_repr()),
            api_identifier: lock_utils::ApiIdentifier::IpAllowlist,
            override_lock_retries: None,
        },
    };
    Box::pin(api::server_wrap(
        Flow::OrganizationIpAllowlistUpdate,
        state,
        &req,
        json_payload.into_inner(),
        |state, _, request, _| {
            ip_allowlist::update_organization_ip_allowlist(state, organization_id.clone(), request)
        },
        &auth::JWTAuthOrganizationFromRoute {
            organization_id: organization_id.clone(),
            required_permission: Permission::MerchantApiKeyIpAllowlistWrite,
        },
        lock_action,
    ))
    .await
}
