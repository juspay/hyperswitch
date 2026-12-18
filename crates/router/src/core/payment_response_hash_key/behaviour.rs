#[cfg(feature = "v1")]
use api_models::admin::{
    MerchantAccountCreate, MerchantAccountUpdate, ProfileCreate, ProfileUpdate,
};
use api_models::admin::{MerchantAccountResponse, PaymentResponseHashKeyRules, ProfileResponse};
#[cfg(feature = "v1")]
use error_stack::report;
use hyperswitch_masking::{PeekInterface, Secret};

use crate::{
    configs::settings::ApiVersionCutoffs,
    services::api_version::{ApiVersion, CallerKind, PresentedUnder, VersionGated},
};
#[cfg(feature = "v1")]
use crate::{
    core::errors::{self, RouterResult},
    services::api_version::ValidatedUnder,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashKeyBehaviour {
    Legacy,
    Enforced,
}

impl VersionGated for HashKeyBehaviour {
    #[cfg(feature = "v1")]
    fn cutoff(cutoffs: &ApiVersionCutoffs) -> Option<ApiVersion> {
        cutoffs.payment_response_hash_key
    }

    #[cfg(feature = "v2")]
    fn cutoff(_cutoffs: &ApiVersionCutoffs) -> Option<ApiVersion> {
        None
    }

    fn forced_for(caller: CallerKind) -> bool {
        matches!(caller, CallerKind::Client)
    }

    fn from_enforced(enforced: bool) -> Self {
        match enforced {
            true => Self::Enforced,
            false => Self::Legacy,
        }
    }
}

#[cfg(feature = "v1")]
pub trait HashKeyFields {
    fn supplies_hash_key(&self) -> bool;

    fn supplies_enable_flag(&self) -> bool;

    fn restricted_field(&self) -> Option<&'static str> {
        self.supplies_hash_key()
            .then_some("payment_response_hash_key")
            .or_else(|| {
                self.supplies_enable_flag()
                    .then_some("enable_payment_response_hash")
            })
    }
}

#[cfg(feature = "v1")]
macro_rules! impl_hash_key_fields {
    ($($request:ty),+ $(,)?) => {
        $(
            impl HashKeyFields for $request {
                fn supplies_hash_key(&self) -> bool {
                    self.payment_response_hash_key.is_some()
                }

                fn supplies_enable_flag(&self) -> bool {
                    self.enable_payment_response_hash.is_some()
                }
            }
        )+
    };
}

#[cfg(feature = "v1")]
impl_hash_key_fields!(
    MerchantAccountCreate,
    MerchantAccountUpdate,
    ProfileCreate,
    ProfileUpdate,
);

impl HashKeyBehaviour {
    pub fn resolve_key_on_create(
        self,
        requested: Option<Secret<String>>,
        inherited: Option<Secret<String>>,
    ) -> Option<Secret<String>> {
        match self {
            Self::Legacy => Some(requested.or(inherited).unwrap_or_else(|| {
                Secret::new(
                    common_utils::crypto::generate_cryptographically_secure_random_string(64),
                )
            })),
            Self::Enforced => None,
        }
    }

    pub fn enable_flag_on_create(self, requested: Option<bool>, inherited: bool) -> bool {
        match self {
            Self::Legacy => requested.unwrap_or(inherited),
            Self::Enforced => true,
        }
    }

    pub fn present_key(self, key: Option<Secret<String>>) -> Option<Secret<String>> {
        match self {
            Self::Legacy => key,
            Self::Enforced => {
                key.map(|key| Secret::new(PaymentResponseHashKeyRules::mask(key.peek())))
            }
        }
    }

    pub fn present_enable_flag(self, flag: bool) -> Option<bool> {
        match self {
            Self::Legacy => Some(flag),
            Self::Enforced => None,
        }
    }
}

#[cfg(feature = "v1")]
impl<R: HashKeyFields> ValidatedUnder<HashKeyBehaviour> for R {
    fn validate_under(&self, behaviour: HashKeyBehaviour) -> RouterResult<()> {
        match behaviour {
            HashKeyBehaviour::Legacy => Ok(()),
            HashKeyBehaviour::Enforced => self.restricted_field().map_or(Ok(()), |field| {
                Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: format!("{field} cannot be set in this request"),
                })
                .attach_printable("Restricted payment response hash key field supplied"))
            }),
        }
    }
}

#[cfg(feature = "v1")]
impl PresentedUnder<HashKeyBehaviour> for MerchantAccountResponse {
    fn present_under(self, behaviour: HashKeyBehaviour) -> Self {
        Self {
            payment_response_hash_key: behaviour.present_key(self.payment_response_hash_key),
            enable_payment_response_hash: self
                .enable_payment_response_hash
                .and_then(|flag| behaviour.present_enable_flag(flag)),
            ..self
        }
    }
}

#[cfg(feature = "v1")]
impl PresentedUnder<HashKeyBehaviour> for ProfileResponse {
    fn present_under(self, behaviour: HashKeyBehaviour) -> Self {
        Self {
            payment_response_hash_key: behaviour.present_key(self.payment_response_hash_key),
            enable_payment_response_hash: self
                .enable_payment_response_hash
                .and_then(|flag| behaviour.present_enable_flag(flag)),
            ..self
        }
    }
}

#[cfg(feature = "v2")]
impl PresentedUnder<HashKeyBehaviour> for MerchantAccountResponse {
    fn present_under(self, _behaviour: HashKeyBehaviour) -> Self {
        self
    }
}

#[cfg(feature = "v2")]
impl PresentedUnder<HashKeyBehaviour> for ProfileResponse {
    fn present_under(self, _behaviour: HashKeyBehaviour) -> Self {
        self
    }
}
