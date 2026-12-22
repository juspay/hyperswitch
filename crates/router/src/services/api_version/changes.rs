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
        reject_profile_update_fields, require_key_for_webhook_url, resolve_hash_key_on_create,
        MerchantCreateFlow, MerchantUpdateFlow, ProfileCreateFlow, ProfileUpdateFlow,
    },
    time_machine,
};

#[cfg(feature = "v1")]
time_machine! {
    HashKeyChange {
        since: [2027-01-01],
        request: [
            Flow::MerchantsAccountCreate => MerchantAccountCreate: reject_merchant_create_fields,
            Flow::MerchantsAccountUpdate => MerchantAccountUpdate: reject_merchant_update_fields,
            Flow::ProfileCreate => ProfileCreate: reject_profile_create_fields,
            Flow::ProfileUpdate => ProfileUpdate: reject_profile_update_fields,
        ],
        response: [
            Flow::MerchantsAccountCreate => MerchantAccountResponse: present_merchant,
            Flow::MerchantsAccountRetrieve => MerchantAccountResponse: present_merchant,
            Flow::MerchantsAccountUpdate => MerchantAccountResponse: present_merchant,
            Flow::MerchantAccountList => Vec<MerchantAccountResponse>: present_merchants,
            Flow::ProfileCreate => ProfileResponse: present_profile,
            Flow::ProfileRetrieve => ProfileResponse: present_profile,
            Flow::ProfileUpdate => ProfileResponse: present_profile,
            Flow::ProfileList => Vec<ProfileResponse>: present_profiles,
        ],
        conditions: [
            Flow::MerchantsAccountCreate => MerchantCreateFlow: resolve_hash_key_on_create,
            Flow::MerchantsAccountCreate => MerchantCreateFlow: require_key_for_webhook_url,
            Flow::MerchantsAccountUpdate => MerchantUpdateFlow: require_key_for_webhook_url,
            Flow::ProfileCreate => ProfileCreateFlow: resolve_hash_key_on_create,
            Flow::ProfileCreate => ProfileCreateFlow: require_key_for_webhook_url,
            Flow::ProfileUpdate => ProfileUpdateFlow: require_key_for_webhook_url,
        ],
    }
}

#[cfg(not(feature = "v1"))]
pub static CHANGES: &[crate::services::api_version::ChangeSpec] = &[];
