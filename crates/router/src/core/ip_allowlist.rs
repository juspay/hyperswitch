//! The IP restriction policy of merchant API keys, read and changed by internal users for any
//! merchant or organization. The routes hold an API lock on the merchant or organization being
//! updated.
//!
//! Each API fetches the owner of the policy ([`MerchantPolicy`] or [`OrganizationPolicy`]); an
//! update builds the [`PolicyChange`] from the request and has the owner apply it.

use std::collections::BTreeSet;

use api_models::ip_allowlist as api;
use common_types::{
    ip_range::AllowedIpRange,
    ip_restriction::{IpRestriction, IpRestrictionStatus},
};
use common_utils::id_type;
use diesel_models::organization::{self, OrganizationBridge};
use error_stack::{report, Report};
use hyperswitch_masking::{PeekInterface, Secret};
use router_env::logger;

use crate::{
    core::errors::{self, utils::StorageErrorExt, RouterResponse, RouterResult},
    routes::SessionState,
    services::{self, authentication::UserFromToken},
    types::domain,
};

pub async fn retrieve_merchant_ip_allowlist(
    state: SessionState,
    merchant_id: id_type::MerchantId,
) -> RouterResponse<api::MerchantIpAllowlistResponse> {
    let merchant = MerchantPolicy::fetch(&state, &merchant_id).await?;
    merchant.into_response(&state).await
}

pub async fn update_merchant_ip_allowlist(
    state: SessionState,
    user: UserFromToken,
    merchant_id: id_type::MerchantId,
    request: api::IpAllowlistUpdateRequest,
) -> RouterResponse<api::MerchantIpAllowlistResponse> {
    let merchant = MerchantPolicy::fetch(&state, &merchant_id).await?;
    let change = PolicyChange::new(merchant.current(), request)?;
    merchant.apply(&state, &user, change).await
}

pub async fn retrieve_organization_ip_allowlist(
    state: SessionState,
    organization_id: id_type::OrganizationId,
) -> RouterResponse<api::OrganizationIpAllowlistResponse> {
    let organization = OrganizationPolicy::fetch(&state, &organization_id).await?;
    Ok(organization.into_response())
}

pub async fn update_organization_ip_allowlist(
    state: SessionState,
    user: UserFromToken,
    organization_id: id_type::OrganizationId,
    request: api::IpAllowlistUpdateRequest,
) -> RouterResponse<api::OrganizationIpAllowlistResponse> {
    let organization = OrganizationPolicy::fetch(&state, &organization_id).await?;
    let change = PolicyChange::new(organization.current(), request)?;
    organization.apply(&state, &user, change).await
}

/// A merchant, the owner of a merchant-level policy, with the key store needed to update it.
struct MerchantPolicy {
    account: domain::MerchantAccount,
    key_store: domain::MerchantKeyStore,
}

impl MerchantPolicy {
    async fn fetch(state: &SessionState, merchant_id: &id_type::MerchantId) -> RouterResult<Self> {
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(
                merchant_id,
                &state.store.get_master_key().to_vec().into(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        let account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(merchant_id, &key_store)
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        Ok(Self { account, key_store })
    }

    fn current(&self) -> Option<&IpRestriction> {
        self.account.ip_restriction.as_ref()
    }

    async fn apply(
        self,
        state: &SessionState,
        user: &UserFromToken,
        change: PolicyChange,
    ) -> RouterResponse<api::MerchantIpAllowlistResponse> {
        let account = state
            .accounts_store
            .update_specific_fields_in_merchant(
                self.account.get_id(),
                domain::MerchantAccountUpdate::IpRestrictionUpdate {
                    ip_restriction: change.policy.clone(),
                },
                &self.key_store,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        change.log(user, account.get_id().get_string_repr());
        Self { account, ..self }.into_response(state).await
    }

    /// The merchant's policy and its organization's, and which of them the merchant's API key
    /// requests are checked against: the merchant's if it has one, otherwise the organization's.
    async fn into_response(
        self,
        state: &SessionState,
    ) -> RouterResponse<api::MerchantIpAllowlistResponse> {
        let organization = OrganizationPolicy::fetch(state, self.account.get_org_id())
            .await?
            .0;
        let effective_level = if self.account.ip_restriction.is_some() {
            Some(api::IpAllowlistLevel::Merchant)
        } else if organization.ip_restriction.is_some() {
            Some(api::IpAllowlistLevel::Organization)
        } else {
            None
        };
        Ok(services::ApplicationResponse::Json(
            api::MerchantIpAllowlistResponse {
                merchant_id: self.account.get_id().clone(),
                organization_id: self.account.get_org_id().clone(),
                merchant_ip_restriction: self.account.ip_restriction,
                organization_ip_restriction: organization.ip_restriction,
                effective_level,
            },
        ))
    }
}

/// An organization, the owner of an organization-level policy.
struct OrganizationPolicy(organization::Organization);

impl OrganizationPolicy {
    async fn fetch(
        state: &SessionState,
        organization_id: &id_type::OrganizationId,
    ) -> RouterResult<Self> {
        state
            .accounts_store
            .find_organization_by_org_id(organization_id)
            .await
            .to_not_found_response(Self::not_found())
            .map(Self)
    }

    fn current(&self) -> Option<&IpRestriction> {
        self.0.ip_restriction.as_ref()
    }

    async fn apply(
        self,
        state: &SessionState,
        user: &UserFromToken,
        change: PolicyChange,
    ) -> RouterResponse<api::OrganizationIpAllowlistResponse> {
        let organization_id = self.0.get_organization_id();
        let organization = state
            .accounts_store
            .update_organization_by_org_id(
                &organization_id,
                organization::OrganizationUpdate::IpRestrictionUpdate {
                    ip_restriction: change.policy.clone(),
                },
            )
            .await
            .to_not_found_response(Self::not_found())?;
        change.log(user, organization_id.get_string_repr());
        Ok(Self(organization).into_response())
    }

    fn into_response(self) -> services::ApplicationResponse<api::OrganizationIpAllowlistResponse> {
        services::ApplicationResponse::Json(api::OrganizationIpAllowlistResponse {
            organization_id: self.0.get_organization_id(),
            ip_restriction: self.0.ip_restriction,
        })
    }

    fn not_found() -> errors::ApiErrorResponse {
        errors::ApiErrorResponse::GenericNotFoundError {
            message: "Organization not found".to_string(),
        }
    }
}

/// A validated change to a stored policy: the policy to store, and what the audit log records.
struct PolicyChange {
    previous: Option<IpRestriction>,
    policy: IpRestriction,
    added: BTreeSet<AllowedIpRange>,
    removed: BTreeSet<AllowedIpRange>,
}

impl PolicyChange {
    /// Removes `remove_ips`, then adds `add_ips`, then sets the status. Rejects removing an entry
    /// that is not in the allowlist, adding one that already is, a request that changes nothing,
    /// and an enabled policy without entries, which would reject every API key request.
    fn new(
        current: Option<&IpRestriction>,
        request: api::IpAllowlistUpdateRequest,
    ) -> RouterResult<Self> {
        let mut policy = current.cloned().unwrap_or(IpRestriction {
            status: IpRestrictionStatus::Shadow,
            allowed_ips: Vec::new(),
        });
        for entry in &request.remove_ips {
            let position = Self::position(&policy, entry)
                .ok_or_else(|| Self::invalid(format!("`{entry}` is not in the allowlist")))?;
            policy.allowed_ips.remove(position);
        }
        let already_present = request
            .add_ips
            .iter()
            .find(|entry| Self::position(&policy, entry).is_some());
        policy.allowed_ips.extend(
            request
                .add_ips
                .iter()
                .map(|entry| Secret::new(entry.to_string())),
        );
        policy.status = request.status.unwrap_or(policy.status);

        if let Some(entry) = already_present {
            Err(Self::invalid(format!(
                "`{entry}` is already in the allowlist"
            )))
        } else if request.status.is_none()
            && request.add_ips.is_empty()
            && request.remove_ips.is_empty()
        {
            Err(Self::invalid("The request changes nothing".to_string()))
        } else if policy.is_enforced() && policy.allowed_ips.is_empty() {
            Err(Self::invalid(
                "An enabled IP restriction policy must allow at least one IP".to_string(),
            ))
        } else {
            Ok(Self {
                previous: current.cloned(),
                policy,
                added: request.add_ips,
                removed: request.remove_ips,
            })
        }
    }

    /// The audit record of the change: who made it, to which merchant or organization, what it
    /// added and removed, and the full previous policy, from which the policy can be restored.
    fn log(&self, user: &UserFromToken, owner_id: &str) {
        let previous_allowed_ips: Vec<&str> = self
            .previous
            .iter()
            .flat_map(|policy| policy.allowed_ips.iter().map(|entry| entry.peek().as_str()))
            .collect();
        logger::info!(
            audit = "ip_allowlist",
            user_id = %user.user_id,
            role_id = %user.role_id,
            owner_id,
            added = ?Self::describe(&self.added),
            removed = ?Self::describe(&self.removed),
            previous_status = ?self.previous.as_ref().map(|policy| policy.status),
            ?previous_allowed_ips,
            status = ?self.policy.status,
            allowed_ip_count = self.policy.allowed_ips.len(),
            "IP allowlist updated"
        );
    }

    /// Where `entry` is stored (`10.0.0.1` is `10.0.0.1/32`). A stored entry that is not a valid
    /// IP matches nothing.
    fn position(policy: &IpRestriction, entry: &AllowedIpRange) -> Option<usize> {
        policy.allowed_ips.iter().position(|stored| {
            stored
                .peek()
                .parse::<AllowedIpRange>()
                .is_ok_and(|stored| stored == *entry)
        })
    }

    fn describe(entries: &BTreeSet<AllowedIpRange>) -> Vec<String> {
        entries.iter().map(ToString::to_string).collect()
    }

    fn invalid(message: String) -> Report<errors::ApiErrorResponse> {
        report!(errors::ApiErrorResponse::InvalidRequestData { message })
    }
}
