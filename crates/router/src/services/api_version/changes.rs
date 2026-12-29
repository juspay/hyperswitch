#[cfg(feature = "v1")]
use api_models::admin::{
    MerchantAccountCreate, MerchantAccountResponse, MerchantAccountUpdate, ProfileCreate,
    ProfileResponse, ProfileUpdate,
};
#[cfg(feature = "v1")]
use router_env::Flow;

#[cfg(feature = "v1")]
use crate::{
    core::payment_response_hash_key::{
        default_enable_flag, legacy_present_merchant, legacy_present_merchants,
        legacy_present_profile, legacy_present_profiles, legacy_reject_merchant_create_fields,
        legacy_reject_merchant_update_fields, legacy_reject_profile_create_fields,
        legacy_reject_profile_update_fields, legacy_resolve_hash_key_and_flag, present_merchant,
        present_merchants, present_profile, present_profiles, reject_merchant_create_fields,
        reject_merchant_update_fields, reject_profile_create_fields, reject_profile_update_fields,
        require_key_for_webhook_url,
    },
    time_machine,
    types::domain,
};

#[cfg(feature = "v1")]
time_machine! {
    default: 2021-01-01,
    {
        since: [2021-01-01],
        api: [
            Flow::MerchantsAccountCreate => {
                request: MerchantAccountCreate => legacy_reject_merchant_create_fields,
                response: MerchantAccountResponse => legacy_present_merchant,
            },
            Flow::MerchantsAccountRetrieve => {
                response: MerchantAccountResponse => legacy_present_merchant,
            },
            Flow::MerchantsAccountUpdate => {
                request: MerchantAccountUpdate => legacy_reject_merchant_update_fields,
                response: MerchantAccountResponse => legacy_present_merchant,
            },
            Flow::MerchantAccountList => {
                response: Vec<MerchantAccountResponse> => legacy_present_merchants,
            },
            Flow::ProfileCreate => {
                request: ProfileCreate => legacy_reject_profile_create_fields,
                response: ProfileResponse => legacy_present_profile,
            },
            Flow::ProfileRetrieve => {
                response: ProfileResponse => legacy_present_profile,
            },
            Flow::ProfileUpdate => {
                request: ProfileUpdate => legacy_reject_profile_update_fields,
                response: ProfileResponse => legacy_present_profile,
            },
            Flow::ProfileList => {
                response: Vec<ProfileResponse> => legacy_present_profiles,
            },
        ],
        storage: [
            domain::MerchantAccount: {
                write: [legacy_resolve_hash_key_and_flag, require_key_for_webhook_url],
            },
            domain::Profile: {
                write: [legacy_resolve_hash_key_and_flag, require_key_for_webhook_url],
            },
        ],
    }
    {
        since: [2027-01-01],
        api: [
            Flow::MerchantsAccountCreate => {
                request: MerchantAccountCreate => reject_merchant_create_fields,
                response: MerchantAccountResponse => present_merchant,
            },
            Flow::MerchantsAccountRetrieve => {
                response: MerchantAccountResponse => present_merchant,
            },
            Flow::MerchantsAccountUpdate => {
                request: MerchantAccountUpdate => reject_merchant_update_fields,
                response: MerchantAccountResponse => present_merchant,
            },
            Flow::MerchantAccountList => {
                response: Vec<MerchantAccountResponse> => present_merchants,
            },
            Flow::ProfileCreate => {
                request: ProfileCreate => reject_profile_create_fields,
                response: ProfileResponse => present_profile,
            },
            Flow::ProfileRetrieve => {
                response: ProfileResponse => present_profile,
            },
            Flow::ProfileUpdate => {
                request: ProfileUpdate => reject_profile_update_fields,
                response: ProfileResponse => present_profile,
            },
            Flow::ProfileList => {
                response: Vec<ProfileResponse> => present_profiles,
            },
        ],
        storage: [
            domain::MerchantAccount: {
                write: [default_enable_flag, require_key_for_webhook_url],
            },
            domain::Profile: {
                write: [default_enable_flag, require_key_for_webhook_url],
            },
        ],
    }
}

#[cfg(not(feature = "v1"))]
pub static CHANGES: &[crate::services::api_version::ChangeSpec] = &[];

#[cfg(not(feature = "v1"))]
pub const REGISTRY: crate::services::api_version::Registry =
    crate::services::api_version::Registry::new(
        crate::services::api_version::ApiVersion::new(time::macros::date!(2021 - 01 - 01)),
        CHANGES,
    );

#[cfg(not(feature = "v1"))]
pub struct TimeMachine;

#[cfg(not(feature = "v1"))]
impl hyperswitch_domain_models::versioning::HookResolver for TimeMachine {
    fn resolve(
        &self,
        dimension: hyperswitch_domain_models::versioning::VersionDimension,
    ) -> hyperswitch_domain_models::versioning::ResolvedStoragePlan {
        REGISTRY.resolve_storage_plan(dimension)
    }
}
