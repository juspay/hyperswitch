use common_enums::EntityType;
use common_types::{primitive_wrappers::SafeString, user::theme::EmailThemeConfig};
use common_utils::{
    date_time, id_type,
    types::{user::ThemeLineage, Url},
};
#[cfg(feature = "postgres")]
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use router_derive::DebugAsDisplay;
use time::PrimitiveDateTime;

#[cfg(feature = "postgres")]
use crate::schema::themes;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "postgres", derive(Identifiable, Queryable, Selectable))]
#[cfg_attr(feature = "deja", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = themes, primary_key(theme_id), check_for_backend(diesel::pg::Pg)))]
pub struct Theme {
    pub theme_id: String,
    pub tenant_id: id_type::TenantId,
    pub org_id: Option<id_type::OrganizationId>,
    pub merchant_id: Option<id_type::MerchantId>,
    pub profile_id: Option<id_type::ProfileId>,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
    pub entity_type: EntityType,
    pub theme_name: SafeString,
    pub email_primary_color: SafeString,
    pub email_foreground_color: SafeString,
    pub email_background_color: SafeString,
    pub email_entity_name: SafeString,
    pub email_entity_logo_url: Url,
    pub theme_config_version: String,
}

#[derive(Clone, Debug, DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(Insertable))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = themes))]
pub struct ThemeNew {
    pub theme_id: String,
    pub tenant_id: id_type::TenantId,
    pub org_id: Option<id_type::OrganizationId>,
    pub merchant_id: Option<id_type::MerchantId>,
    pub profile_id: Option<id_type::ProfileId>,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
    pub entity_type: EntityType,
    pub theme_name: SafeString,
    pub email_primary_color: SafeString,
    pub email_foreground_color: SafeString,
    pub email_background_color: SafeString,
    pub email_entity_name: SafeString,
    pub email_entity_logo_url: Url,
    pub theme_config_version: String,
}

impl ThemeNew {
    pub fn new(
        theme_id: String,
        theme_name: SafeString,
        lineage: ThemeLineage,
        email_config: EmailThemeConfig,
    ) -> Self {
        let now = date_time::now();
        let theme_config_version = now.assume_utc().unix_timestamp().to_string();
        Self {
            theme_id,
            theme_name,
            tenant_id: lineage.tenant_id().to_owned(),
            org_id: lineage.org_id().cloned(),
            merchant_id: lineage.merchant_id().cloned(),
            profile_id: lineage.profile_id().cloned(),
            entity_type: lineage.entity_type(),
            created_at: now,
            last_modified_at: now,
            email_primary_color: email_config.primary_color,
            email_foreground_color: email_config.foreground_color,
            email_background_color: email_config.background_color,
            email_entity_name: email_config.entity_name,
            email_entity_logo_url: email_config.entity_logo_url,
            theme_config_version,
        }
    }
}

impl Theme {
    pub fn email_config(&self) -> EmailThemeConfig {
        EmailThemeConfig {
            primary_color: self.email_primary_color.clone(),
            foreground_color: self.email_foreground_color.clone(),
            background_color: self.email_background_color.clone(),
            entity_name: self.email_entity_name.clone(),
            entity_logo_url: self.email_entity_logo_url.clone(),
        }
    }
}

#[derive(Clone, Debug, DebugAsDisplay)]
#[cfg_attr(feature = "postgres", derive(AsChangeset))]
#[cfg_attr(feature = "mongodb", derive(router_derive::MongoDocument))]
#[cfg_attr(any(feature = "postgres", feature = "mongodb"), diesel(table_name = themes))]
pub struct ThemeUpdateInternal {
    pub email_primary_color: Option<SafeString>,
    pub email_foreground_color: Option<SafeString>,
    pub email_background_color: Option<SafeString>,
    pub email_entity_name: Option<SafeString>,
    pub email_entity_logo_url: Option<Url>,
    pub last_modified_at: PrimitiveDateTime,
    pub theme_config_version: Option<String>,
}

#[derive(Clone)]
pub enum ThemeUpdate {
    EmailConfig { email_config: EmailThemeConfig },
    ThemeConfig,
}

impl From<ThemeUpdate> for ThemeUpdateInternal {
    fn from(value: ThemeUpdate) -> Self {
        let now = date_time::now();
        let theme_config_version = now.assume_utc().unix_timestamp().to_string();
        match value {
            ThemeUpdate::EmailConfig { email_config } => Self {
                email_primary_color: Some(email_config.primary_color),
                email_foreground_color: Some(email_config.foreground_color),
                email_background_color: Some(email_config.background_color),
                email_entity_name: Some(email_config.entity_name),
                email_entity_logo_url: Some(email_config.entity_logo_url),
                last_modified_at: now,
                theme_config_version: None,
            },
            ThemeUpdate::ThemeConfig => Self {
                email_primary_color: None,
                email_foreground_color: None,
                email_background_color: None,
                email_entity_name: None,
                email_entity_logo_url: None,
                last_modified_at: now,
                theme_config_version: Some(theme_config_version),
            },
        }
    }
}
