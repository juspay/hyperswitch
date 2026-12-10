use std::{
    collections::HashSet,
    ops::{Deref, Not},
    str::FromStr,
    sync::LazyLock,
};

use api_models::{
    admin as admin_api, organization as api_org, user as user_api, user_role as user_role_api,
};
use base64::Engine;
use common_enums::EntityType;
use common_utils::{
    crypto::Encryptable,
    id_type,
    new_type::MerchantName,
    pii, type_name,
    types::keymanager::{EncryptionTransferRequest, Identifier},
};
use diesel_models::{
    enums::{TotpStatus, UserRoleVersion, UserStatus},
    organization::{self as diesel_org, Organization, OrganizationBridge},
    user as storage_user,
    user_role::{UserRole, UserRoleNew},
};
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::api::ApplicationResponse;
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use time::PrimitiveDateTime;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    consts,
    core::{
        admin,
        errors::{UserErrors, UserResult},
    },
    db::GlobalStorageInterface,
    routes::SessionState,
    services::{
        self,
        authentication::{AuthenticationDataWithOrg, UserFromToken},
    },
    types::{domain, transformers::ForeignFrom},
    utils::{self, user::password},
};

pub mod dashboard_metadata;
pub mod decision_manager;
pub use decision_manager::*;
pub mod oidc;
pub mod user_authentication_method;

use super::{types as domain_types, UserKeyStore};

#[derive(Clone)]
pub struct UserName(Secret<String>);

impl UserName {
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserName::new", makes))]
    pub fn new(name: Secret<String>) -> UserResult<Self> {
        let name = name.expose();
        let is_empty_or_whitespace = name.trim().is_empty();
        let is_too_long = name.graphemes(true).count() > consts::user::MAX_NAME_LENGTH;

        let forbidden_characters = ['/', '(', ')', '"', '<', '>', '\\', '{', '}'];
        let contains_forbidden_characters = name.chars().any(|g| forbidden_characters.contains(&g));

        if is_empty_or_whitespace || is_too_long || contains_forbidden_characters {
            Err(UserErrors::NameParsingError.into())
        } else {
            Ok(Self(name.into()))
        }
    }

    pub fn get_secret(self) -> Secret<String> {
        self.0
    }
}

impl TryFrom<pii::Email> for UserName {
    type Error = error_stack::Report<UserErrors>;

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<UserName as TryFrom<pii::Email>>::try_from", makes))]
    fn try_from(value: pii::Email) -> UserResult<Self> {
        Self::new(Secret::new(
            value
                .peek()
                .split_once('@')
                .ok_or(UserErrors::InvalidEmailError)?
                .0
                .to_string(),
        ))
    }
}

#[derive(Clone, Debug)]
pub struct UserEmail(pii::Email);

static BLOCKED_EMAIL: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let blocked_emails_content = include_str!("../../utils/user/blocker_emails.txt");
    let blocked_emails: HashSet<String> = blocked_emails_content
        .lines()
        .map(|s| s.trim().to_owned())
        .collect();
    blocked_emails
});

impl UserEmail {
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserEmail::new", makes))]
    pub fn new(email: Secret<String, pii::EmailStrategy>) -> UserResult<Self> {
        use validator::ValidateEmail;

        let email_string = email.expose().to_lowercase();
        let email =
            pii::Email::from_str(&email_string).change_context(UserErrors::EmailParsingError)?;

        if email_string.validate_email() {
            let (_username, domain) = match email_string.as_str().split_once('@') {
                Some((u, d)) => (u, d),
                None => return Err(UserErrors::EmailParsingError.into()),
            };

            if BLOCKED_EMAIL.contains(domain) {
                return Err(UserErrors::InvalidEmailError.into());
            }
            Ok(Self(email))
        } else {
            Err(UserErrors::EmailParsingError.into())
        }
    }

    pub fn from_pii_email(email: pii::Email) -> UserResult<Self> {
        let email_string = email.expose().map(|inner| inner.to_lowercase());
        Self::new(email_string)
    }

    pub fn into_inner(self) -> pii::Email {
        self.0
    }

    pub fn get_inner(&self) -> &pii::Email {
        &self.0
    }

    pub fn get_secret(self) -> Secret<String, pii::EmailStrategy> {
        (*self.0).clone()
    }

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserEmail::extract_domain"))]
    pub fn extract_domain(&self) -> UserResult<&str> {
        let (_username, domain) = self
            .peek()
            .split_once('@')
            .ok_or(UserErrors::InternalServerError)?;

        Ok(domain)
    }
}

impl TryFrom<pii::Email> for UserEmail {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: pii::Email) -> Result<Self, Self::Error> {
        Self::from_pii_email(value)
    }
}

impl Deref for UserEmail {
    type Target = Secret<String, pii::EmailStrategy>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Clone)]
pub struct UserPassword(Secret<String>);

impl UserPassword {
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserPassword::new", makes))]
    pub fn new(password: Secret<String>) -> UserResult<Self> {
        let password = password.expose();

        let mut has_upper_case = false;
        let mut has_lower_case = false;
        let mut has_numeric_value = false;
        let mut has_special_character = false;
        let mut has_whitespace = false;

        for c in password.chars() {
            has_upper_case = has_upper_case || c.is_uppercase();
            has_lower_case = has_lower_case || c.is_lowercase();
            has_numeric_value = has_numeric_value || c.is_numeric();
            has_special_character = has_special_character || !c.is_alphanumeric();
            has_whitespace = has_whitespace || c.is_whitespace();
        }

        let is_password_format_valid = has_upper_case
            && has_lower_case
            && has_numeric_value
            && has_special_character
            && !has_whitespace;

        let is_too_long = password.graphemes(true).count() > consts::user::MAX_PASSWORD_LENGTH;
        let is_too_short = password.graphemes(true).count() < consts::user::MIN_PASSWORD_LENGTH;

        if is_too_short || is_too_long || !is_password_format_valid {
            return Err(UserErrors::PasswordParsingError.into());
        }
        Ok(Self(password.into()))
    }

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserPassword::new_password_without_validation", makes))]
    pub fn new_password_without_validation(password: Secret<String>) -> UserResult<Self> {
        let password = password.expose();
        if password.is_empty() {
            return Err(UserErrors::PasswordParsingError.into());
        }
        Ok(Self(password.into()))
    }

    pub fn get_secret(&self) -> Secret<String> {
        self.0.clone()
    }
}

#[derive(Clone)]
pub struct UserCompanyName(String);

impl UserCompanyName {
    pub fn new(company_name: String) -> UserResult<Self> {
        let company_name = company_name.trim();
        let is_empty_or_whitespace = company_name.is_empty();
        let is_too_long =
            company_name.graphemes(true).count() > consts::user::MAX_COMPANY_NAME_LENGTH;

        let is_all_valid_characters = company_name
            .chars()
            .all(|x| x.is_alphanumeric() || x.is_ascii_whitespace() || x == '_');
        if is_empty_or_whitespace || is_too_long || !is_all_valid_characters {
            Err(UserErrors::CompanyNameParsingError.into())
        } else {
            Ok(Self(company_name.to_string()))
        }
    }

    pub fn get_secret(self) -> String {
        self.0
    }
}

#[derive(Clone)]
pub struct NewUserOrganization(diesel_org::OrganizationNew);

impl NewUserOrganization {
    pub async fn insert_org_in_db(self, state: SessionState) -> UserResult<Organization> {
        state
            .accounts_store
            .insert_organization(self.0)
            .await
            .map_err(|e| {
                if e.current_context().is_db_unique_violation() {
                    e.change_context(UserErrors::DuplicateOrganizationId)
                } else {
                    e.change_context(UserErrors::InternalServerError)
                }
            })
            .attach_printable("Error while inserting organization")
    }

    pub fn get_organization_id(&self) -> id_type::OrganizationId {
        self.0.get_organization_id()
    }
}

impl TryFrom<user_api::SignUpWithMerchantIdRequest> for NewUserOrganization {
    type Error = error_stack::Report<UserErrors>;
    fn try_from(value: user_api::SignUpWithMerchantIdRequest) -> UserResult<Self> {
        let org_type = value.organization_type.unwrap_or_default();
        let new_organization = api_org::OrganizationNew::new(
            org_type,
            Some(UserCompanyName::new(value.company_name)?.get_secret()),
        );
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Ok(Self(db_organization))
    }
}

impl From<user_api::SignUpRequest> for NewUserOrganization {
    fn from(_value: user_api::SignUpRequest) -> Self {
        let new_organization =
            api_org::OrganizationNew::new(common_enums::OrganizationType::Standard, None);
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Self(db_organization)
    }
}

impl From<user_api::ConnectAccountRequest> for NewUserOrganization {
    fn from(_value: user_api::ConnectAccountRequest) -> Self {
        let new_organization =
            api_org::OrganizationNew::new(common_enums::OrganizationType::Standard, None);
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Self(db_organization)
    }
}

impl From<(user_api::CreateInternalUserRequest, id_type::OrganizationId)> for NewUserOrganization {
    fn from(
        (_value, org_id): (user_api::CreateInternalUserRequest, id_type::OrganizationId),
    ) -> Self {
        let new_organization = api_org::OrganizationNew {
            org_id,
            org_type: common_enums::OrganizationType::Standard,
            org_name: None,
        };
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Self(db_organization)
    }
}

impl From<UserMerchantCreateRequestWithToken> for NewUserOrganization {
    fn from(value: UserMerchantCreateRequestWithToken) -> Self {
        Self(diesel_org::OrganizationNew::new(
            value.2.org_id,
            common_enums::OrganizationType::Standard,
            Some(value.1.company_name),
        ))
    }
}

impl From<user_api::PlatformAccountCreateRequest> for NewUserOrganization {
    fn from(value: user_api::PlatformAccountCreateRequest) -> Self {
        let new_organization = api_org::OrganizationNew::new(
            common_enums::OrganizationType::Platform,
            Some(value.organization_name.expose()),
        );
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Self(db_organization)
    }
}

type InviteeUserRequestWithInvitedUserToken = (user_api::InviteUserRequest, UserFromToken);
impl From<InviteeUserRequestWithInvitedUserToken> for NewUserOrganization {
    fn from(_value: InviteeUserRequestWithInvitedUserToken) -> Self {
        let new_organization =
            api_org::OrganizationNew::new(common_enums::OrganizationType::Standard, None);
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Self(db_organization)
    }
}

impl From<(user_api::CreateTenantUserRequest, MerchantAccountIdentifier)> for NewUserOrganization {
    fn from(
        (_value, merchant_account_identifier): (
            user_api::CreateTenantUserRequest,
            MerchantAccountIdentifier,
        ),
    ) -> Self {
        let new_organization = api_org::OrganizationNew {
            org_id: merchant_account_identifier.org_id,
            org_type: common_enums::OrganizationType::Standard,
            org_name: None,
        };
        let db_organization = ForeignFrom::foreign_from(new_organization);
        Self(db_organization)
    }
}

impl ForeignFrom<api_models::user::UserOrgMerchantCreateRequest>
    for diesel_models::organization::OrganizationNew
{
    fn foreign_from(item: api_models::user::UserOrgMerchantCreateRequest) -> Self {
        let org_id = id_type::OrganizationId::default();
        let api_models::user::UserOrgMerchantCreateRequest {
            organization_name,
            organization_details,
            metadata,
            ..
        } = item;
        let mut org_new_db = Self::new(
            org_id,
            common_enums::OrganizationType::Standard,
            Some(organization_name.expose()),
        );
        org_new_db.organization_details = organization_details;
        org_new_db.metadata = metadata;
        org_new_db
    }
}

#[derive(Clone)]
pub struct MerchantId(String);

impl MerchantId {
    pub fn new(merchant_id: String) -> UserResult<Self> {
        let merchant_id = merchant_id.trim().to_lowercase().replace(' ', "_");
        let is_empty_or_whitespace = merchant_id.is_empty();

        let is_all_valid_characters = merchant_id.chars().all(|x| x.is_alphanumeric() || x == '_');
        if is_empty_or_whitespace || !is_all_valid_characters {
            Err(UserErrors::MerchantIdParsingError.into())
        } else {
            Ok(Self(merchant_id.to_string()))
        }
    }

    pub fn get_secret(&self) -> String {
        self.0.clone()
    }
}

impl TryFrom<MerchantId> for id_type::MerchantId {
    type Error = error_stack::Report<UserErrors>;
    fn try_from(value: MerchantId) -> Result<Self, Self::Error> {
        Self::try_from(std::borrow::Cow::from(value.0))
            .change_context(UserErrors::MerchantIdParsingError)
            .attach_printable("Could not convert user merchant_id to merchant_id type")
    }
}

#[derive(Clone)]
pub struct NewUserMerchant {
    merchant_id: id_type::MerchantId,
    company_name: Option<UserCompanyName>,
    new_organization: NewUserOrganization,
    product_type: Option<common_enums::MerchantProductType>,
    merchant_account_type: Option<common_enums::MerchantAccountType>,
}

impl TryFrom<UserCompanyName> for MerchantName {
    // We should ideally not get this error because all the validations are done for company name
    type Error = error_stack::Report<UserErrors>;

    fn try_from(company_name: UserCompanyName) -> Result<Self, Self::Error> {
        Self::try_new(company_name.get_secret()).change_context(UserErrors::CompanyNameParsingError)
    }
}

impl NewUserMerchant {
    pub fn get_company_name(&self) -> Option<String> {
        self.company_name.clone().map(UserCompanyName::get_secret)
    }

    pub fn get_merchant_id(&self) -> id_type::MerchantId {
        self.merchant_id.clone()
    }

    pub fn get_new_organization(&self) -> NewUserOrganization {
        self.new_organization.clone()
    }

    pub fn get_product_type(&self) -> Option<common_enums::MerchantProductType> {
        self.product_type
    }

    pub async fn check_if_already_exists_in_db(&self, state: SessionState) -> UserResult<()> {
        let merchant_id = self.get_merchant_id();
        let key_store_master_key = state.store.get_master_key().to_vec().into();
        if state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
            .await
            .is_ok()
        {
            return Err(UserErrors::MerchantAccountCreationError(format!(
                "Merchant with {:?} already exists",
                self.get_merchant_id()
            ))
            .into());
        }
        Ok(())
    }

    #[cfg(feature = "v2")]
    fn create_merchant_account_request(&self) -> UserResult<admin_api::MerchantAccountCreate> {
        let merchant_name = if let Some(company_name) = self.company_name.clone() {
            MerchantName::try_from(company_name)
        } else {
            MerchantName::try_new("merchant".to_string())
                .change_context(UserErrors::InternalServerError)
                .attach_printable("merchant name validation failed")
        }
        .map(Secret::new)?;

        Ok(admin_api::MerchantAccountCreate {
            merchant_name,
            organization_id: self.new_organization.get_organization_id(),
            metadata: None,
            merchant_details: None,
            product_type: self.get_product_type(),
        })
    }

    #[cfg(feature = "v1")]
    fn create_merchant_account_request(&self) -> UserResult<admin_api::MerchantAccountCreate> {
        Ok(admin_api::MerchantAccountCreate {
            merchant_id: self.get_merchant_id(),
            metadata: None,
            locker_id: None,
            return_url: None,
            merchant_name: self.get_company_name().map(Secret::new),
            webhook_details: None,
            publishable_key: None,
            organization_id: Some(self.new_organization.get_organization_id()),
            merchant_details: None,
            routing_algorithm: None,
            parent_merchant_id: None,
            sub_merchants_enabled: None,
            frm_routing_algorithm: None,
            #[cfg(feature = "payouts")]
            payout_routing_algorithm: None,
            primary_business_details: None,
            payment_response_hash_key: None,
            enable_payment_response_hash: None,
            redirect_to_merchant_with_http_post: None,
            pm_collect_link_config: None,
            product_type: self.get_product_type(),
            merchant_account_type: self.merchant_account_type,
            network_tokenization_credentials: None,
        })
    }

    #[cfg(feature = "v1")]
    pub async fn create_new_merchant_and_insert_in_db(
        &self,
        state: SessionState,
    ) -> UserResult<domain::MerchantAccount> {
        self.check_if_already_exists_in_db(state.clone()).await?;

        let merchant_account_create_request = self
            .create_merchant_account_request()
            .attach_printable("Unable to construct merchant account create request")?;
        let org_id = merchant_account_create_request
            .clone()
            .organization_id
            .ok_or(UserErrors::InternalServerError)?;
        let ApplicationResponse::Json(merchant_account_response) =
            Box::pin(admin::create_merchant_account(
                state.clone(),
                merchant_account_create_request,
                Some(AuthenticationDataWithOrg {
                    organization_id: org_id,
                }),
            ))
            .await
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Error while creating merchant")?
        else {
            return Err(UserErrors::InternalServerError.into());
        };

        let key_store_master_key = state.store.get_master_key().to_vec().into();
        let merchant_key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(
                &merchant_account_response.merchant_id,
                &key_store_master_key,
            )
            .await
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Failed to retrieve merchant key store by merchant_id")?;

        let merchant_account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(
                &merchant_account_response.merchant_id,
                &merchant_key_store,
            )
            .await
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Failed to retrieve merchant account by merchant_id")?;
        Ok(merchant_account)
    }

    #[cfg(feature = "v2")]
    pub async fn create_new_merchant_and_insert_in_db(
        &self,
        state: SessionState,
    ) -> UserResult<domain::MerchantAccount> {
        self.check_if_already_exists_in_db(state.clone()).await?;

        let merchant_account_create_request = self
            .create_merchant_account_request()
            .attach_printable("unable to construct merchant account create request")?;

        let ApplicationResponse::Json(merchant_account_response) = Box::pin(
            admin::create_merchant_account(state.clone(), merchant_account_create_request, None),
        )
        .await
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Error while creating a merchant")?
        else {
            return Err(UserErrors::InternalServerError.into());
        };

        let profile_create_request = admin_api::ProfileCreate {
            profile_name: consts::user::DEFAULT_PROFILE_NAME.to_string(),
            ..Default::default()
        };

        let key_store_master_key = state.store.get_master_key().to_vec().into();
        let merchant_key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(
                &merchant_account_response.id,
                &key_store_master_key,
            )
            .await
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Failed to retrieve merchant key store by merchant_id")?;

        let merchant_account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(
                &merchant_account_response.id,
                &merchant_key_store,
            )
            .await
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Failed to retrieve merchant account by merchant_id")?;

        let platform = domain::Platform::new(
            merchant_account.clone(),
            merchant_key_store.clone(),
            merchant_account.clone(),
            merchant_key_store.clone(),
            None,
        );

        Box::pin(admin::create_profile(
            state,
            profile_create_request,
            platform.get_processor().clone(),
        ))
        .await
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Error while creating a profile")?;
        Ok(merchant_account)
    }
}

impl TryFrom<user_api::SignUpRequest> for NewUserMerchant {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: user_api::SignUpRequest) -> UserResult<Self> {
        let merchant_id = id_type::MerchantId::new_from_unix_timestamp();
        let new_organization = NewUserOrganization::from(value);
        let product_type = Some(consts::user::DEFAULT_PRODUCT_TYPE);
        Ok(Self {
            company_name: None,
            merchant_id,
            new_organization,
            product_type,
            merchant_account_type: None,
        })
    }
}

impl TryFrom<user_api::ConnectAccountRequest> for NewUserMerchant {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: user_api::ConnectAccountRequest) -> UserResult<Self> {
        let merchant_id = id_type::MerchantId::new_from_unix_timestamp();
        let new_organization = NewUserOrganization::from(value);
        let product_type = Some(consts::user::DEFAULT_PRODUCT_TYPE);
        Ok(Self {
            company_name: None,
            merchant_id,
            new_organization,
            product_type,
            merchant_account_type: None,
        })
    }
}

impl TryFrom<user_api::SignUpWithMerchantIdRequest> for NewUserMerchant {
    type Error = error_stack::Report<UserErrors>;
    fn try_from(value: user_api::SignUpWithMerchantIdRequest) -> UserResult<Self> {
        let company_name = Some(UserCompanyName::new(value.company_name.clone())?);
        let merchant_id = MerchantId::new(value.company_name.clone())?;
        let new_organization = NewUserOrganization::try_from(value)?;
        let product_type = Some(consts::user::DEFAULT_PRODUCT_TYPE);
        let merchant_account_type = match new_organization.0.organization_type {
            common_enums::OrganizationType::Platform => {
                Some(common_enums::MerchantAccountType::Platform)
            }
            common_enums::OrganizationType::Standard => {
                Some(common_enums::MerchantAccountType::Standard)
            }
        };
        Ok(Self {
            company_name,
            merchant_id: id_type::MerchantId::try_from(merchant_id)?,
            new_organization,
            product_type,
            merchant_account_type,
        })
    }
}

impl
    TryFrom<(
        user_api::CreateInternalUserRequest,
        id_type::OrganizationId,
        id_type::MerchantId,
    )> for NewUserMerchant
{
    type Error = error_stack::Report<UserErrors>;

    fn try_from(
        (request, org_id, merchant_id): (
            user_api::CreateInternalUserRequest,
            id_type::OrganizationId,
            id_type::MerchantId,
        ),
    ) -> UserResult<Self> {
        let new_organization = NewUserOrganization::from((request, org_id));

        Ok(Self {
            company_name: None,
            merchant_id,
            new_organization,
            product_type: None,
            merchant_account_type: None,
        })
    }
}

impl TryFrom<InviteeUserRequestWithInvitedUserToken> for NewUserMerchant {
    type Error = error_stack::Report<UserErrors>;
    fn try_from(value: InviteeUserRequestWithInvitedUserToken) -> UserResult<Self> {
        let merchant_id = value.clone().1.merchant_id;
        let new_organization = NewUserOrganization::from(value);
        Ok(Self {
            company_name: None,
            merchant_id,
            new_organization,
            product_type: None,
            merchant_account_type: None,
        })
    }
}

impl From<(user_api::CreateTenantUserRequest, MerchantAccountIdentifier)> for NewUserMerchant {
    fn from(value: (user_api::CreateTenantUserRequest, MerchantAccountIdentifier)) -> Self {
        let merchant_id = value.1.merchant_id.clone();
        let new_organization = NewUserOrganization::from(value);
        Self {
            company_name: None,
            merchant_id,
            new_organization,
            product_type: None,
            merchant_account_type: None,
        }
    }
}

type UserMerchantCreateRequestWithToken =
    (UserFromStorage, user_api::UserMerchantCreate, UserFromToken);

impl TryFrom<UserMerchantCreateRequestWithToken> for NewUserMerchant {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: UserMerchantCreateRequestWithToken) -> UserResult<Self> {
        let merchant_id =
            utils::user::generate_env_specific_merchant_id(value.1.company_name.clone())?;
        let (user_from_storage, user_merchant_create, user_from_token) = value;
        Ok(Self {
            merchant_id,
            company_name: Some(UserCompanyName::new(
                user_merchant_create.company_name.clone(),
            )?),
            product_type: user_merchant_create.product_type,
            merchant_account_type: user_merchant_create.merchant_account_type.map(Into::into),
            new_organization: NewUserOrganization::from((
                user_from_storage,
                user_merchant_create,
                user_from_token,
            )),
        })
    }
}

impl TryFrom<user_api::PlatformAccountCreateRequest> for NewUserMerchant {
    type Error = error_stack::Report<UserErrors>;

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<NewUserMerchant as TryFrom<user_api::PlatformAccountCreateRequest>>::try_from"))]
    fn try_from(value: user_api::PlatformAccountCreateRequest) -> UserResult<Self> {
        let merchant_id = utils::user::generate_env_specific_merchant_id(
            value.organization_name.clone().expose(),
        )?;

        let new_organization = NewUserOrganization::from(value);
        Ok(Self {
            company_name: None,
            merchant_id,
            new_organization,
            product_type: Some(consts::user::DEFAULT_PRODUCT_TYPE),
            merchant_account_type: None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct MerchantAccountIdentifier {
    pub merchant_id: id_type::MerchantId,
    pub org_id: id_type::OrganizationId,
}

#[derive(Clone)]
pub struct NewUser {
    name: UserName,
    email: UserEmail,
    password: Option<NewUserPassword>,
    new_merchant: NewUserMerchant,
}

#[derive(Clone)]
pub struct NewUserPassword {
    password: UserPassword,
    is_temporary: bool,
}

impl Deref for NewUserPassword {
    type Target = UserPassword;

    fn deref(&self) -> &Self::Target {
        &self.password
    }
}

impl NewUser {
    pub fn get_email(&self) -> UserEmail {
        self.email.clone()
    }

    pub fn get_name(&self) -> Secret<String> {
        self.name.clone().get_secret()
    }

    pub fn get_new_merchant(&self) -> NewUserMerchant {
        self.new_merchant.clone()
    }

    pub fn get_password(&self) -> Option<UserPassword> {
        self.password
            .as_ref()
            .map(|password| password.deref().clone())
    }

    pub async fn insert_or_reactivate_user_in_db(
        &self,
        db: &dyn GlobalStorageInterface,
    ) -> UserResult<UserFromStorage> {
        let existing_user = match db.find_user_by_user_email(&self.get_email()).await {
            Ok(user) => Some(UserFromStorage::from(user)),
            Err(e) => {
                if e.current_context().is_db_not_found() {
                    None
                } else {
                    return Err(e.change_context(UserErrors::InternalServerError));
                }
            }
        };

        if existing_user.as_ref().is_some_and(|user| user.is_active()) {
            return Err(report!(UserErrors::UserExists));
        }

        match existing_user {
            Some(user_from_db) => {
                let hashed_password = self
                    .get_password()
                    .map(|user_password| {
                        password::generate_password_hash(user_password.get_secret())
                    })
                    .transpose()?;
                let last_password_modified_at =
                    hashed_password.is_some().then(common_utils::date_time::now);
                db.reactivate_user_by_user_id(
                    user_from_db.get_user_id(),
                    storage_user::ReactivateUserUpdate {
                        new_name: Some(self.get_name().expose()),
                        new_password: hashed_password,
                        last_password_modified_at,
                    },
                )
                .await
                .map(|user| user.into())
                .change_context(UserErrors::InternalServerError)
            }
            None => db
                .insert_user(self.clone().try_into()?)
                .await
                .map(UserFromStorage::from)
                .change_context(UserErrors::InternalServerError),
        }
        .attach_printable("Error while inserting user")
    }

    pub async fn check_if_user_is_active_in_db(&self, state: SessionState) -> UserResult<()> {
        if state
            .global_store
            .find_active_user_by_user_email(&self.get_email())
            .await
            .is_ok()
        {
            return Err(report!(UserErrors::UserExists));
        }
        Ok(())
    }

    pub async fn insert_user_and_merchant_in_db(
        &self,
        state: SessionState,
    ) -> UserResult<UserFromStorage> {
        self.check_if_user_is_active_in_db(state.clone()).await?;
        let db = state.global_store.as_ref();
        let merchant_id = self.get_new_merchant().get_merchant_id();
        self.new_merchant
            .create_new_merchant_and_insert_in_db(state.clone())
            .await?;

        // If Platform org, update organization with platform_merchant_id
        match self.new_merchant.new_organization.0.organization_type {
            common_enums::OrganizationType::Platform => {
                common_utils::fp_utils::when(
                    !matches!(
                        self.new_merchant.merchant_account_type,
                        Some(common_enums::MerchantAccountType::Platform)
                    ),
                    || {
                        Err(
                            report!(UserErrors::InvalidPlatformOperation).attach_printable(
                                "Merchant account type must be Platform for Platform organization",
                            ),
                        )
                    },
                )?;

                let org_update =
                    diesel_models::organization::OrganizationUpdate::UpdatePlatformMerchant {
                        platform_merchant_id: merchant_id.clone(),
                    };

                let organization_id = self.new_merchant.new_organization.get_organization_id();
                state
                    .accounts_store
                    .update_organization_by_org_id(&organization_id, org_update)
                    .await
                    .change_context(UserErrors::InternalServerError)
                    .attach_printable("Failed to update organization with platform_merchant_id")?;
            }
            common_enums::OrganizationType::Standard => {}
        }

        let created_user = self.insert_or_reactivate_user_in_db(db).await;
        if created_user.is_err() {
            let _ = admin::merchant_account_delete(state, merchant_id).await;
        };
        created_user
    }

    pub fn get_no_level_user_role(
        self,
        role_id: String,
        user_status: UserStatus,
        user_id: String,
    ) -> NewUserRole<NoLevel> {
        let now = common_utils::date_time::now();

        NewUserRole {
            status: user_status,
            created_by: user_id.clone(),
            last_modified_by: user_id.clone(),
            user_id,
            role_id,
            created_at: now,
            last_modified: now,
            entity: NoLevel,
        }
    }

    pub async fn insert_org_level_user_role_in_db(
        self,
        state: SessionState,
        role_id: String,
        user_status: UserStatus,
        user_id: String,
    ) -> UserResult<UserRole> {
        let org_id = self
            .get_new_merchant()
            .get_new_organization()
            .get_organization_id();

        let org_user_role = self
            .get_no_level_user_role(role_id, user_status, user_id)
            .add_entity(OrganizationLevel {
                tenant_id: state.tenant.tenant_id.clone(),
                org_id,
            });

        org_user_role.insert_in_v2(&state).await
    }
}

// deja: the signup user_id is a raw random UUIDv4. Wrapped in an annotated helper
// so it replays to the recorded value — otherwise the `users` INSERT diverges and
// runs live (collides with the record-phase user, rolling signup back).
#[cfg_attr(
    feature = "deja",
    deja::id(component = "router::user", operation = "generate_user_id", codec = SerdeCodec,
        on_miss = { use common_utils::synth_shape::Synthesize as _; __deja_miss.uuid().to_string() },)
)]
fn generate_user_id() -> String {
    common_utils::generate_uuid_v4().to_string()
}

impl TryFrom<NewUser> for storage_user::UserNew {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: NewUser) -> UserResult<Self> {
        let hashed_password = value
            .password
            .as_ref()
            .map(|password| password::generate_password_hash(password.get_secret()))
            .transpose()?;

        let now = common_utils::date_time::now();
        Ok(Self {
            user_id: generate_user_id(),
            name: value.get_name(),
            email: value.get_email().into_inner(),
            password: hashed_password,
            is_verified: false,
            created_at: Some(now),
            last_modified_at: Some(now),
            totp_status: TotpStatus::NotSet,
            totp_secret: None,
            totp_recovery_codes: None,
            last_password_modified_at: value
                .password
                .and_then(|password_inner| password_inner.is_temporary.not().then_some(now)),
            lineage_context: None,
            is_active: true,
        })
    }
}

impl TryFrom<(user_api::SignUpWithMerchantIdRequest, bool)> for NewUser {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(
        (value, accept_password): (user_api::SignUpWithMerchantIdRequest, bool),
    ) -> UserResult<Self> {
        let email = value.email.clone().try_into()?;
        let name = UserName::new(value.name.clone())?;
        let password = value
            .password
            .clone()
            .filter(|_| accept_password)
            .map(|password| {
                UserPassword::new(password).map(|password| NewUserPassword {
                    password,
                    is_temporary: false,
                })
            })
            .transpose()?;
        let new_merchant = NewUserMerchant::try_from(value)?;

        Ok(Self {
            name,
            email,
            password,
            new_merchant,
        })
    }
}

impl TryFrom<user_api::SignUpRequest> for NewUser {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: user_api::SignUpRequest) -> UserResult<Self> {
        let email = value.email.clone().try_into()?;
        let name = UserName::try_from(value.email.clone())?;
        let password = NewUserPassword {
            password: UserPassword::new(value.password.clone())?,
            is_temporary: false,
        };
        let new_merchant = NewUserMerchant::try_from(value)?;

        Ok(Self {
            name,
            email,
            password: Some(password),
            new_merchant,
        })
    }
}

impl TryFrom<user_api::ConnectAccountRequest> for NewUser {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(value: user_api::ConnectAccountRequest) -> UserResult<Self> {
        let email = value.email.clone().try_into()?;
        let name = UserName::try_from(value.email.clone())?;
        let new_merchant = NewUserMerchant::try_from(value)?;

        Ok(Self {
            name,
            email,
            password: None,
            new_merchant,
        })
    }
}

impl
    TryFrom<(
        user_api::CreateInternalUserRequest,
        id_type::OrganizationId,
        id_type::MerchantId,
    )> for NewUser
{
    type Error = error_stack::Report<UserErrors>;

    fn try_from(
        (value, org_id, merchant_id): (
            user_api::CreateInternalUserRequest,
            id_type::OrganizationId,
            id_type::MerchantId,
        ),
    ) -> UserResult<Self> {
        let email = value.email.clone().try_into()?;
        let name = UserName::new(value.name.clone())?;
        let new_merchant = NewUserMerchant::try_from((value, org_id, merchant_id))?;

        Ok(Self {
            name,
            email,
            password: None,
            new_merchant,
        })
    }
}

impl TryFrom<InviteeUserRequestWithInvitedUserToken> for NewUser {
    type Error = error_stack::Report<UserErrors>;
    fn try_from(value: InviteeUserRequestWithInvitedUserToken) -> UserResult<Self> {
        let email = value.0.email.clone().try_into()?;
        let name = UserName::new(value.0.name.clone())?;
        let password = cfg!(not(feature = "email")).then_some(NewUserPassword {
            password: UserPassword::new(password::get_temp_password())?,
            is_temporary: true,
        });
        let new_merchant = NewUserMerchant::try_from(value)?;

        Ok(Self {
            name,
            email,
            password,
            new_merchant,
        })
    }
}

impl TryFrom<(user_api::CreateTenantUserRequest, MerchantAccountIdentifier)> for NewUser {
    type Error = error_stack::Report<UserErrors>;

    fn try_from(
        (value, merchant_account_identifier): (
            user_api::CreateTenantUserRequest,
            MerchantAccountIdentifier,
        ),
    ) -> UserResult<Self> {
        let email = value.email.clone().try_into()?;
        let name = UserName::new(value.name.clone())?;
        let password = NewUserPassword {
            password: UserPassword::new(value.password.clone())?,
            is_temporary: false,
        };
        let new_merchant = NewUserMerchant::from((value, merchant_account_identifier));

        Ok(Self {
            name,
            email,
            password: Some(password),
            new_merchant,
        })
    }
}

#[derive(Clone)]
pub struct UserFromStorage(pub storage_user::User);

impl From<storage_user::User> for UserFromStorage {
    fn from(value: storage_user::User) -> Self {
        Self(value)
    }
}

impl UserFromStorage {
    pub fn get_user_id(&self) -> &str {
        self.0.user_id.as_str()
    }

    pub fn compare_password(&self, candidate: &Secret<String>) -> UserResult<bool> {
        match self.0.password.as_ref() {
            Some(password) => password::is_correct_password(candidate, password),
            None => Ok(false),
        }
    }

    pub fn get_name(&self) -> Secret<String> {
        self.0.name.clone()
    }

    pub fn get_email(&self) -> pii::Email {
        self.0.email.clone()
    }

    #[cfg(feature = "email")]
    pub fn get_verification_days_left(&self, state: &SessionState) -> UserResult<Option<i64>> {
        if self.0.is_verified {
            return Ok(None);
        }

        let allowed_unverified_duration =
            time::Duration::days(state.conf.email.allowed_unverified_days);

        let user_created = self.0.created_at.date();
        let last_date_for_verification = user_created
            .checked_add(allowed_unverified_duration)
            .ok_or(UserErrors::InternalServerError)?;

        let today = common_utils::date_time::now().date();
        if today >= last_date_for_verification {
            return Err(UserErrors::UnverifiedUser.into());
        }

        let days_left_for_verification = last_date_for_verification - today;
        Ok(Some(days_left_for_verification.whole_days()))
    }

    pub fn is_verified(&self) -> bool {
        self.0.is_verified
    }

    pub fn is_password_rotate_required(&self, state: &SessionState) -> UserResult<bool> {
        if self.0.password.is_none() {
            return Ok(true);
        }
        let last_password_modified_at =
            if let Some(last_password_modified_at) = self.0.last_password_modified_at {
                last_password_modified_at.date()
            } else {
                return Ok(true);
            };

        let password_change_duration =
            time::Duration::days(state.conf.user.password_validity_in_days.into());
        let last_date_for_password_rotate = last_password_modified_at
            .checked_add(password_change_duration)
            .ok_or(UserErrors::InternalServerError)?;

        let today = common_utils::date_time::now().date();
        let days_left_for_password_rotate = last_date_for_password_rotate - today;

        Ok(days_left_for_password_rotate.whole_days() < 0)
    }

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserFromStorage::get_or_create_key_store", makes))]
    pub async fn get_or_create_key_store(&self, state: &SessionState) -> UserResult<UserKeyStore> {
        let master_key = state.store.get_master_key();
        let key_manager_state = &state.into();
        let key_store_result = state
            .global_store
            .get_user_key_store_by_user_id(self.get_user_id(), &master_key.to_vec().into())
            .await;

        if let Ok(key_store) = key_store_result {
            Ok(key_store)
        } else if key_store_result
            .as_ref()
            .map_err(|e| e.current_context().is_db_not_found())
            .err()
            .unwrap_or(false)
        {
            let key = services::generate_aes256_key()
                .change_context(UserErrors::InternalServerError)
                .attach_printable("Unable to generate aes 256 key")?;

            common_utils::keymanager::transfer_key_to_key_manager(
                key_manager_state,
                EncryptionTransferRequest {
                    identifier: Identifier::User(self.get_user_id().to_string()),
                    key: hyperswitch_masking::StrongSecret::new(consts::BASE64_ENGINE.encode(key)),
                },
            )
            .await
            .change_context(UserErrors::InternalServerError)?;

            let key_store = UserKeyStore {
                user_id: self.get_user_id().to_string(),
                key: domain_types::crypto_operation(
                    key_manager_state,
                    type_name!(UserKeyStore),
                    domain_types::CryptoOperation::EncryptLocally(key.to_vec().into()),
                    Identifier::User(self.get_user_id().to_string()),
                    master_key,
                )
                .await
                .and_then(|val| val.try_into_operation())
                .change_context(UserErrors::InternalServerError)?,
                created_at: common_utils::date_time::now(),
            };

            state
                .global_store
                .insert_user_key_store(key_store, &master_key.to_vec().into())
                .await
                .change_context(UserErrors::InternalServerError)
        } else {
            Err(key_store_result
                .err()
                .map(|e| e.change_context(UserErrors::InternalServerError))
                .unwrap_or(UserErrors::InternalServerError.into()))
        }
    }

    pub fn get_totp_status(&self) -> TotpStatus {
        self.0.totp_status
    }

    pub fn get_recovery_codes(&self) -> Option<Vec<Secret<String>>> {
        self.0.totp_recovery_codes.clone()
    }

    pub fn is_active(&self) -> bool {
        self.0.is_active.unwrap_or(true)
    }

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "UserFromStorage::decrypt_and_get_totp_secret"))]
    pub async fn decrypt_and_get_totp_secret(
        &self,
        state: &SessionState,
    ) -> UserResult<Option<Secret<String>>> {
        if self.0.totp_secret.is_none() {
            return Ok(None);
        }
        let key_manager_state = &state.into();
        let user_key_store = state
            .global_store
            .get_user_key_store_by_user_id(
                self.get_user_id(),
                &state.store.get_master_key().to_vec().into(),
            )
            .await
            .change_context(UserErrors::InternalServerError)?;

        Ok(
            domain_types::crypto_operation::<String, hyperswitch_masking::WithType>(
                key_manager_state,
                type_name!(storage_user::User),
                domain_types::CryptoOperation::DecryptOptional(self.0.totp_secret.clone()),
                Identifier::User(user_key_store.user_id.clone()),
                user_key_store.key.peek(),
            )
            .await
            .and_then(|val| val.try_into_optionaloperation())
            .change_context(UserErrors::InternalServerError)?
            .map(Encryptable::into_inner),
        )
    }
}

impl ForeignFrom<UserStatus> for user_role_api::UserStatus {
    fn foreign_from(value: UserStatus) -> Self {
        match value {
            UserStatus::Active => Self::Active,
            UserStatus::InvitationSent => Self::InvitationSent,
        }
    }
}

#[derive(Clone)]
pub struct RoleName(String);

impl RoleName {
    pub fn new(name: String) -> UserResult<Self> {
        let is_empty_or_whitespace = name.trim().is_empty();
        let is_too_long = name.graphemes(true).count() > consts::user_role::MAX_ROLE_NAME_LENGTH;

        if is_empty_or_whitespace || is_too_long || name.contains(' ') {
            Err(UserErrors::RoleNameParsingError.into())
        } else {
            Ok(Self(name.to_lowercase()))
        }
    }

    pub fn get_role_name(self) -> String {
        self.0
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct RecoveryCodes(pub Vec<Secret<String>>);

impl RecoveryCodes {
    pub fn generate_new() -> Self {
        Self(
            Self::generate_new_inner()
                .into_iter()
                .map(Secret::new)
                .collect(),
        )
    }

    // deja: the codes are drawn from the RNG, so a replay cannot reproduce the
    // stored row or the response unless the draw is recorded. Returns plain
    // `String`s on purpose: masking::Secret serializes lossily to "***", which
    // would record a useless masked value -- same reason as
    // `generate_password_hash_inner`. The caller re-wraps immediately.
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::id(
            component = "router::user",
            operation = "generate_recovery_codes",
            codec = SerdeCodec,
            // Codes shaped as the body builds them: two alphanumeric halves joined
            // by a hyphen. One carved draw keeps the codes distinct.
            on_miss = {
                use common_utils::synth_shape::Synthesize as _;
                __deja_miss
                    .alphanumeric_words(
                        consts::user::RECOVERY_CODES_COUNT,
                        consts::user::RECOVERY_CODE_LENGTH,
                    )
                    .into_iter()
                    .map(|word| {
                        let (head, tail) =
                            word.split_at(consts::user::RECOVERY_CODE_LENGTH / 2);
                        format!("{head}-{tail}")
                    })
                    .collect()
            },
        )
    )]
    fn generate_new_inner() -> Vec<String> {
        (0..consts::user::RECOVERY_CODES_COUNT)
            .map(|_| {
                let code_part_1 = common_utils::generate_random_alphanumeric_string(
                    consts::user::RECOVERY_CODE_LENGTH / 2,
                );
                let code_part_2 = common_utils::generate_random_alphanumeric_string(
                    consts::user::RECOVERY_CODE_LENGTH / 2,
                );

                format!("{code_part_1}-{code_part_2}")
            })
            .collect()
    }

    pub fn get_hashed(&self) -> UserResult<Vec<Secret<String>>> {
        self.0
            .iter()
            .cloned()
            .map(password::generate_password_hash)
            .collect::<Result<Vec<_>, _>>()
    }

    pub fn into_inner(self) -> Vec<Secret<String>> {
        self.0
    }
}

// This is for easier construction
#[derive(Clone)]
pub struct NoLevel;

#[derive(Clone)]
pub struct TenantLevel {
    pub tenant_id: id_type::TenantId,
}

#[derive(Clone)]
pub struct OrganizationLevel {
    pub tenant_id: id_type::TenantId,
    pub org_id: id_type::OrganizationId,
}

#[derive(Clone)]
pub struct MerchantLevel {
    pub tenant_id: id_type::TenantId,
    pub org_id: id_type::OrganizationId,
    pub merchant_id: id_type::MerchantId,
}

#[derive(Clone)]
pub struct ProfileLevel {
    pub tenant_id: id_type::TenantId,
    pub org_id: id_type::OrganizationId,
    pub merchant_id: id_type::MerchantId,
    pub profile_id: id_type::ProfileId,
}

#[derive(Clone)]
pub struct NewUserRole<E: Clone> {
    pub user_id: String,
    pub role_id: String,
    pub status: UserStatus,
    pub created_by: String,
    pub last_modified_by: String,
    pub created_at: PrimitiveDateTime,
    pub last_modified: PrimitiveDateTime,
    pub entity: E,
}

impl NewUserRole<NoLevel> {
    pub fn add_entity<T>(self, entity: T) -> NewUserRole<T>
    where
        T: Clone,
    {
        NewUserRole {
            entity,
            user_id: self.user_id,
            role_id: self.role_id,
            status: self.status,
            created_by: self.created_by,
            last_modified_by: self.last_modified_by,
            created_at: self.created_at,
            last_modified: self.last_modified,
        }
    }
}

pub struct EntityInfo {
    tenant_id: id_type::TenantId,
    org_id: Option<id_type::OrganizationId>,
    merchant_id: Option<id_type::MerchantId>,
    profile_id: Option<id_type::ProfileId>,
    entity_id: String,
    entity_type: EntityType,
}

impl From<TenantLevel> for EntityInfo {
    fn from(value: TenantLevel) -> Self {
        Self {
            entity_id: value.tenant_id.get_string_repr().to_owned(),
            entity_type: EntityType::Tenant,
            tenant_id: value.tenant_id,
            org_id: None,
            merchant_id: None,
            profile_id: None,
        }
    }
}

impl From<OrganizationLevel> for EntityInfo {
    fn from(value: OrganizationLevel) -> Self {
        Self {
            entity_id: value.org_id.get_string_repr().to_owned(),
            entity_type: EntityType::Organization,
            tenant_id: value.tenant_id,
            org_id: Some(value.org_id),
            merchant_id: None,
            profile_id: None,
        }
    }
}

impl From<MerchantLevel> for EntityInfo {
    fn from(value: MerchantLevel) -> Self {
        Self {
            entity_id: value.merchant_id.get_string_repr().to_owned(),
            entity_type: EntityType::Merchant,
            tenant_id: value.tenant_id,
            org_id: Some(value.org_id),
            merchant_id: Some(value.merchant_id),
            profile_id: None,
        }
    }
}

impl From<ProfileLevel> for EntityInfo {
    fn from(value: ProfileLevel) -> Self {
        Self {
            entity_id: value.profile_id.get_string_repr().to_owned(),
            entity_type: EntityType::Profile,
            tenant_id: value.tenant_id,
            org_id: Some(value.org_id),
            merchant_id: Some(value.merchant_id),
            profile_id: Some(value.profile_id),
        }
    }
}

impl<E> NewUserRole<E>
where
    E: Clone + Into<EntityInfo>,
{
    fn convert_to_new_v2_role(self, entity: EntityInfo) -> UserRoleNew {
        UserRoleNew {
            user_id: self.user_id,
            role_id: self.role_id,
            status: self.status,
            created_by: self.created_by,
            last_modified_by: self.last_modified_by,
            created_at: self.created_at,
            last_modified: self.last_modified,
            org_id: entity.org_id,
            merchant_id: entity.merchant_id,
            profile_id: entity.profile_id,
            entity_id: Some(entity.entity_id),
            entity_type: Some(entity.entity_type),
            version: UserRoleVersion::V2,
            tenant_id: entity.tenant_id,
        }
    }

    pub async fn insert_in_v2(self, state: &SessionState) -> UserResult<UserRole> {
        let entity = self.entity.clone();

        let new_v2_role = self.convert_to_new_v2_role(entity.into());

        state
            .global_store
            .insert_user_role(new_v2_role)
            .await
            .change_context(UserErrors::InternalServerError)
    }
}

#[cfg(test)]
mod recovery_codes_tests {
    use std::collections::HashSet;

    use super::RecoveryCodes;
    use crate::consts;

    // deja: `generate_new_inner` draws `RECOVERY_CODES_COUNT` codes from the
    // RNG. "eight strings of the right length and charset" is the property a
    // replay's shape assertions would naturally catch; pairwise distinctness
    // is not visible from either code's shape alone. If a replay ever served
    // the same recorded draw to two of the eight slots -- the same shape a
    // fork-numbering collision takes -- two of a user's recovery codes would
    // authenticate identically, and a test asserting only format or length
    // would not notice.
    #[test]
    fn recovery_codes_are_pairwise_distinct() {
        let codes = RecoveryCodes::generate_new_inner();
        assert_eq!(codes.len(), consts::user::RECOVERY_CODES_COUNT);

        let unique: HashSet<&String> = codes.iter().collect();
        assert_eq!(
            unique.len(),
            codes.len(),
            "two of the generated recovery codes are identical: {codes:?}"
        );
    }
}
