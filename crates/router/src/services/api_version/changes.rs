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
        present_merchant, present_merchants, present_profile, present_profiles,
        reject_merchant_create_fields, reject_merchant_update_fields, reject_profile_create_fields,
        reject_profile_update_fields, resolve_hash_key_on_create,
    },
    time_machine,
};

#[cfg(feature = "v1")]
time_machine! {
    {
        since: [2027-01-01],
        api: [
            Flow::MerchantsAccountCreate => {
                request: MerchantAccountCreate => reject_merchant_create_fields,
                response: MerchantAccountResponse => present_merchant,
                conditions: MerchantAccountCreate => resolve_hash_key_on_create,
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
                conditions: ProfileCreate => resolve_hash_key_on_create,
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
        ]
    }
}

#[cfg(not(feature = "v1"))]
pub static CHANGES: &[crate::services::api_version::ChangeSpec] = &[];
