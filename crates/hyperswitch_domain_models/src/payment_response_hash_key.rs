use hyperswitch_masking::{PeekInterface, Secret};

#[cfg(feature = "v1")]
use crate::{business_profile::Profile, merchant_account::MerchantAccount};

#[derive(Clone, Debug)]
pub struct EffectiveHashKey(Option<Secret<String>>);

impl EffectiveHashKey {
    pub fn from_candidates(own: Option<Secret<String>>, fallback: Option<Secret<String>>) -> Self {
        Self(own.or(fallback))
    }

    #[cfg(feature = "v1")]
    pub fn for_profile(profile: &Profile, merchant_account: &MerchantAccount) -> Self {
        Self::from_candidates(
            profile.payment_response_hash_key.clone(),
            merchant_account.payment_response_hash_key.clone(),
        )
    }

    pub fn peek(&self) -> Option<&str> {
        self.0.as_ref().map(|key| key.peek().as_str())
    }
}
