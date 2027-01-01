//! Single-use callback URLs for routes whose URLs carry no other credential.
//!
//! A random token in the URL path is stored in Redis with the merchant the callback is for. The
//! first request that presents the token consumes it, so each URL works once. A module defines
//! its routes and implements [`CallbackFields`] for them; this module stores and consumes tokens.

use common_enums::MerchantAccountType;
use common_utils::{ext_traits::StringExt, id_type};
use error_stack::{report, ResultExt};
use hyperswitch_masking::Secret;

use crate::{
    core::errors::{self, RouterResult, StorageErrorExt},
    routes::SessionState,
    services::authentication::{self, AuthenticateAndFetch, AuthenticationType},
    types::domain,
};

/// Path parameter that carries the token in every callback route.
pub const CALLBACK_TOKEN: &str = "{callback_token}";

/// A callback route together with the resource its token is issued for.
pub trait CallbackFields {
    /// Name of the route. A token only works on the route it was issued for.
    fn route_name(&self) -> &'static str;

    /// Id of the resource in the route's path, such as the session id.
    fn resource_id(&self) -> &str;
}

fn callback_key(fields: &impl CallbackFields, callback_token: &str) -> redis_interface::RedisKey {
    format!(
        "callback_token_{}_{}_{callback_token}",
        fields.route_name(),
        fields.resource_id()
    )
    .into()
}

/// A callback URL and its pending Redis registration.
pub struct CallbackUrl {
    url: Secret<String>,
    key: redis_interface::RedisKey,
}

impl CallbackUrl {
    /// Issues a token for `fields`. `url` builds the callback URL from the token.
    pub fn new(fields: &impl CallbackFields, url: impl FnOnce(&str) -> String) -> Self {
        let callback_token = common_utils::generate_uuid_v4().to_string();
        Self {
            url: Secret::new(url(&callback_token)),
            key: callback_key(fields, &callback_token),
        }
    }

    pub fn url(&self) -> &Secret<String> {
        &self.url
    }

    /// Stores the token with the merchant the callback is for, usable for `expiry` seconds.
    pub async fn persist(
        self,
        state: &SessionState,
        merchant_id: &id_type::MerchantId,
        expiry: i64,
    ) -> RouterResult<()> {
        let result = state
            .store
            .get_redis_conn()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get redis connection")?
            .serialize_and_set_key_if_not_exist(&self.key, merchant_id, Some(expiry))
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to store the callback token")?;
        match result {
            redis_interface::SetnxReply::KeySet => Ok(()),
            redis_interface::SetnxReply::KeyNotSet => {
                Err(report!(errors::ApiErrorResponse::InternalServerError))
                    .attach_printable("The callback token is already stored")
            }
        }
    }
}

/// Authentication for callback routes: the token in the path is the credential. Consuming it
/// returns the merchant it was issued for, so a second request with the same URL is refused.
pub struct CallbackTokenAuth {
    key: redis_interface::RedisKey,
}

impl CallbackTokenAuth {
    pub fn new(fields: &impl CallbackFields, callback_token: &str) -> Self {
        Self {
            key: callback_key(fields, callback_token),
        }
    }
}

#[async_trait::async_trait]
impl AuthenticateAndFetch<domain::Platform, SessionState> for CallbackTokenAuth {
    async fn authenticate_and_fetch(
        &self,
        _request_headers: &actix_web::http::header::HeaderMap,
        state: &SessionState,
    ) -> RouterResult<(domain::Platform, AuthenticationType)> {
        let merchant_id: id_type::MerchantId = state
            .store
            .get_redis_conn()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get redis connection")?
            .consume_key(&self.key)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)?
            .ok_or(errors::ApiErrorResponse::Unauthorized)?
            .parse_struct("MerchantId")
            .change_context(errors::ApiErrorResponse::InternalServerError)?;
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(
                &merchant_id,
                &state.store.get_master_key().to_vec().into(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        let merchant_account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
        let platform = match merchant_account.merchant_account_type {
            MerchantAccountType::Connected => {
                let (platform_account, platform_key_store) =
                    authentication::get_platform_account_and_key_store(state, &merchant_account)
                        .await?;
                domain::Platform::new(
                    platform_account,
                    platform_key_store,
                    merchant_account,
                    key_store,
                    None,
                )
            }
            MerchantAccountType::Standard | MerchantAccountType::Platform => domain::Platform::new(
                merchant_account.clone(),
                key_store.clone(),
                merchant_account,
                key_store,
                None,
            ),
        };
        Ok((platform, AuthenticationType::MerchantId { merchant_id }))
    }
}
