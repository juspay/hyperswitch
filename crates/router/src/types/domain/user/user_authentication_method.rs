use common_enums::SsoAuthType;
use common_types::user::user_auth::{
    AuthMethod, AuthMethodV1, MagicLinkConfig, SsoConfig, SsoConfigV1,
};
use common_utils::pii;
use error_stack::report;

use crate::{
    core::errors::{UserErrors, UserResult},
    routes::SessionState,
    types::domain::{UserEmail, UserFromStorage},
    utils,
};

#[async_trait::async_trait]
pub trait AuthMethodExt {
    async fn validate_existing_user(
        &self,
        state: &SessionState,
        user: &UserFromStorage,
    ) -> UserResult<()>;

    fn validate_existing_user_with_roles(
        &self,
        user: &UserFromStorage,
        role_ids: &[String],
    ) -> UserResult<()>;

    fn validate_new_user(&self, email: &pii::Email, role_id: &str) -> UserResult<()>;

    fn get_sso_config(&self) -> UserResult<&SsoConfigV1>;
}

#[async_trait::async_trait]
impl AuthMethodExt for AuthMethod {
    async fn validate_existing_user(
        &self,
        state: &SessionState,
        user: &UserFromStorage,
    ) -> UserResult<()> {
        let role_ids =
            utils::user::user_auth::get_role_ids_for_user(state, user.get_user_id()).await?;

        self.validate_existing_user_with_roles(user, &role_ids)
    }

    fn validate_existing_user_with_roles(
        &self,
        user: &UserFromStorage,
        role_ids: &[String],
    ) -> UserResult<()> {
        ensure_unrestricted(self, &user.get_email(), role_ids)
    }

    fn validate_new_user(&self, email: &pii::Email, role_id: &str) -> UserResult<()> {
        ensure_unrestricted(self, email, &[role_id.to_owned()])
    }

    fn get_sso_config(&self) -> UserResult<&SsoConfigV1> {
        match self {
            Self::V1(
                AuthMethodV1::Okta(SsoConfig::V1(sso_config))
                | AuthMethodV1::Google(SsoConfig::V1(sso_config))
                | AuthMethodV1::MicrosoftEntraId(SsoConfig::V1(sso_config)),
            ) => Ok(sso_config),
            Self::V1(AuthMethodV1::MagicLink(_)) => {
                Err(report!(UserErrors::InvalidUserAuthMethodOperation))
            }
        }
    }
}

fn ensure_unrestricted(
    auth_method: &AuthMethod,
    email: &pii::Email,
    role_ids: &[String],
) -> UserResult<()> {
    let restrictions = match auth_method {
        AuthMethod::V1(AuthMethodV1::MagicLink(MagicLinkConfig::V1(config))) => {
            &config.restrictions
        }
        AuthMethod::V1(
            AuthMethodV1::Okta(SsoConfig::V1(config))
            | AuthMethodV1::Google(SsoConfig::V1(config))
            | AuthMethodV1::MicrosoftEntraId(SsoConfig::V1(config)),
        ) => &config.restrictions,
    };

    let user_email = UserEmail::from_pii_email(email.clone())?;
    let email_domain = user_email.extract_domain()?;

    (!restrictions
        .as_ref()
        .is_some_and(|restrictions| restrictions.is_restricted(email_domain, role_ids)))
    .then_some(())
    .ok_or(UserErrors::InvalidUserAuthMethodOperation.into())
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SsoStateV2 {
    pub id: String,
    pub sso_type: SsoAuthType,
}
