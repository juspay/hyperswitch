use hyperswitch_masking::Secret;

use crate::{business_profile::Profile, merchant_account::MerchantAccount};

pub trait HierarchicalConfig {
    type Dimension<'a>;
    type Output;
    const NAME: &'static str;

    fn resolve(dimension: &Self::Dimension<'_>) -> Option<Self::Output>;
}

#[derive(Clone, Copy)]
pub enum MerPro<'a> {
    Merchant {
        merchant: &'a MerchantAccount,
    },
    Profile {
        merchant: &'a MerchantAccount,
        profile: &'a Profile,
    },
}

pub struct PaymentResponseHashKey;

pub struct EnablePaymentResponseHash;

#[cfg(feature = "v1")]
impl HierarchicalConfig for PaymentResponseHashKey {
    type Dimension<'a> = MerPro<'a>;
    type Output = Secret<String>;
    const NAME: &'static str = "payment_response_hash_key";

    fn resolve(dimension: &MerPro<'_>) -> Option<Secret<String>> {
        match dimension {
            MerPro::Merchant { merchant } => merchant.payment_response_hash_key.clone(),
            MerPro::Profile { merchant, profile } => profile
                .payment_response_hash_key
                .clone()
                .or_else(|| merchant.payment_response_hash_key.clone()),
        }
    }
}

#[cfg(feature = "v1")]
impl HierarchicalConfig for EnablePaymentResponseHash {
    type Dimension<'a> = MerPro<'a>;
    type Output = bool;
    const NAME: &'static str = "enable_payment_response_hash";

    fn resolve(dimension: &MerPro<'_>) -> Option<bool> {
        match dimension {
            MerPro::Merchant { merchant } => Some(merchant.enable_payment_response_hash),
            MerPro::Profile { profile, .. } => Some(profile.enable_payment_response_hash),
        }
    }
}
