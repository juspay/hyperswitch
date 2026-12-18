pub mod metrics;

use std::{collections::HashMap, path::PathBuf};

use api_models::observability::notifier::AlertSeverity;
pub use common_types::observability::notify::chat::{ChatDestination, ChatProvider};
use config::{Environment, File};
use error_stack::ResultExt;
use external_services::{
    chat_service::{
        slack::{SlackClient, SlackConfig},
        xyne::{XyneClient, XyneConfig},
        ChatClient, ChatResult,
    },
    email::{EmailClientConfigs, EmailSettings},
    managers::secrets_management::SecretsManagementConfig,
};
use hyperswitch_interfaces::{
    secrets_interface::secret_state::{SecretState, SecretStateContainer, SecuredSecret},
    types::Proxy,
};
use hyperswitch_masking::{PeekInterface, Secret};
use router_env::{config::Log, env, logger};
use serde::Deserialize;

use self::metrics::MetricsSettings;
use crate::errors;

const CONFIG_FILE_NAME: &str = "observability.toml";

#[derive(clap::Parser, Default)]
#[cfg_attr(feature = "vergen", command(version = router_env::version!()))]
pub struct CmdLineConf {
    /// Config file.
    /// Application will look for "config/observability.toml" if this option isn't specified.
    #[arg(short = 'f', long, value_name = "FILE")]
    pub config_path: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Settings<S: SecretState> {
    pub server: Server,
    pub log: Log,
    pub database: SecretStateContainer<Database, S>,
    pub auth: SecretStateContainer<AuthSettings, S>,
    pub proxy: Proxy,
    pub chat: SecretStateContainer<ChatSettings, S>,
    pub email: EmailSettings,
    pub metrics: SecretStateContainer<MetricsSettings, S>,
    pub secrets_management: SecretsManagementConfig,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Server {
    pub port: u16,
    pub workers: usize,
    pub host: String,
    pub shutdown_timeout: u64,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8085,
            workers: 1,
            shutdown_timeout: 5,
        }
    }
}

impl Server {
    pub fn validate(&self) -> Result<(), errors::ConfigurationError> {
        if self.host.trim().is_empty() {
            return Err(errors::ConfigurationError::ConfigParsingError(
                "server host must not be empty".into(),
            ));
        }
        if self.workers == 0 {
            return Err(errors::ConfigurationError::ConfigParsingError(
                "server workers must be greater than 0".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Database {
    pub username: String,
    pub password: Secret<String>,
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub pool_size: u32,
    pub connection_timeout: u64,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            username: "db_user".to_string(),
            password: Secret::new("db_pass".to_string()),
            host: "localhost".to_string(),
            port: 5432,
            dbname: "observability".to_string(),
            pool_size: 5,
            connection_timeout: 10,
        }
    }
}

impl Database {
    pub fn get_database_url(&self) -> String {
        format!(
            "postgres://{}:{}@{}:{}/{}",
            self.username,
            self.password.peek(),
            self.host,
            self.port,
            self.dbname
        )
    }

    pub fn validate(&self) -> Result<(), errors::ConfigurationError> {
        let empty_field = [
            ("username", self.username.is_empty()),
            ("password", self.password.peek().is_empty()),
            ("host", self.host.is_empty()),
            ("dbname", self.dbname.is_empty()),
        ]
        .into_iter()
        .find_map(|(field, is_empty)| is_empty.then_some(field));
        match empty_field {
            Some(field) => Err(errors::ConfigurationError::ConfigParsingError(format!(
                "database {field} must not be empty"
            ))),
            None => Ok(()),
        }
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct AuthSettings {
    pub internal_api_key: Secret<String>,
    pub admin_api_key: Secret<String>,
}

impl AuthSettings {
    pub fn validate(&self) -> Result<(), errors::ConfigurationError> {
        let empty_key = [
            ("internal_api_key", &self.internal_api_key),
            ("admin_api_key", &self.admin_api_key),
        ]
        .into_iter()
        .find_map(|(name, key)| key.peek().trim().is_empty().then_some(name));
        match empty_key {
            Some(name) => Err(errors::ConfigurationError::ConfigParsingError(format!(
                "auth {name} must not be empty"
            ))),
            None => Ok(()),
        }
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default)]
pub struct ChatSettings {
    pub slack: Option<SlackSettings>,
    pub xyne: Option<XyneSettings>,
    pub destinations: HashMap<String, ChatDestination>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SlackSettings {
    #[serde(flatten)]
    pub client: SlackConfig,
    #[serde(default)]
    pub style: ChatStyle,
}

#[derive(Debug, Deserialize, Clone)]
pub struct XyneSettings {
    #[serde(flatten)]
    pub client: XyneConfig,
    #[serde(default)]
    pub style: ChatStyle,
}

pub trait ChatProviderSettings {
    fn client(&self, proxy: Proxy) -> ChatResult<Box<dyn ChatClient>>;
    fn style(&self) -> &ChatStyle;
}

impl ChatProviderSettings for SlackSettings {
    fn client(&self, proxy: Proxy) -> ChatResult<Box<dyn ChatClient>> {
        Ok(Box::new(SlackClient::new(self.client.clone(), proxy)?))
    }

    fn style(&self) -> &ChatStyle {
        &self.style
    }
}

impl ChatProviderSettings for XyneSettings {
    fn client(&self, proxy: Proxy) -> ChatResult<Box<dyn ChatClient>> {
        Ok(Box::new(XyneClient::new(self.client.clone(), proxy)?))
    }

    fn style(&self) -> &ChatStyle {
        &self.style
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct ChatStyle {
    pub sev1: SeverityStyle,
    pub sev2: SeverityStyle,
    pub sev3: SeverityStyle,
    pub resolved: SeverityStyle,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SeverityStyle {
    pub marker: String,
    pub line: Line,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Line {
    pub colour: String,
}

impl ChatStyle {
    pub fn severity(&self, severity: AlertSeverity) -> &SeverityStyle {
        match severity {
            AlertSeverity::Sev1 => &self.sev1,
            AlertSeverity::Sev2 => &self.sev2,
            AlertSeverity::Sev3 => &self.sev3,
            AlertSeverity::Resolved => &self.resolved,
        }
    }
}

impl Default for ChatStyle {
    fn default() -> Self {
        Self {
            sev1: SeverityStyle::new(":red_circle:", "#b71c1c"),
            sev2: SeverityStyle::new(":large_orange_circle:", "#e65100"),
            sev3: SeverityStyle::new(":large_yellow_circle:", "#f9a825"),
            resolved: SeverityStyle::new(":large_green_circle:", "#2eb886"),
        }
    }
}

impl SeverityStyle {
    fn new(marker: &str, colour: &str) -> Self {
        Self {
            marker: marker.to_owned(),
            line: Line::new(colour),
        }
    }
}

impl Line {
    fn new(colour: &str) -> Self {
        Self {
            colour: colour.to_owned(),
        }
    }
}

impl ChatSettings {
    pub fn provider(&self, provider: ChatProvider) -> Option<&dyn ChatProviderSettings> {
        let settings: &dyn ChatProviderSettings = match provider {
            ChatProvider::Slack => self.slack.as_ref()?,
            ChatProvider::Xyne => self.xyne.as_ref()?,
        };
        Some(settings)
    }

    pub fn validate(&self) -> Result<(), errors::ConfigurationError> {
        // Ids set from the environment are lowercased and split on `__`, so only ids that survive
        // that round trip are accepted.
        let invalid_id = self
            .destinations
            .keys()
            .find(|id| id.is_empty() || id.contains("__") || **id != id.to_lowercase());
        if let Some(id) = invalid_id {
            return Err(errors::ConfigurationError::ConfigParsingError(format!(
                "chat destination id `{id}` must be lowercase, non-empty and free of `__`, so \
                 that it can be set from the environment"
            )));
        }
        let missing_channel = self
            .destinations
            .iter()
            .find(|(_, destination)| destination.channel.trim().is_empty());
        if let Some((id, _)) = missing_channel {
            return Err(errors::ConfigurationError::ConfigParsingError(format!(
                "chat destination `{id}` must name a channel"
            )));
        }
        let unconfigured_provider = self
            .destinations
            .iter()
            .find(|(_, destination)| self.provider(destination.provider).is_none());
        if let Some((id, destination)) = unconfigured_provider {
            return Err(errors::ConfigurationError::ConfigParsingError(format!(
                "chat destination `{id}` uses {:?}, which is not configured",
                destination.provider
            )));
        }
        Ok(())
    }
}

fn validate_email(email: &EmailSettings) -> Result<(), errors::ConfigurationError> {
    email
        .validate()
        .map_err(|error| errors::ConfigurationError::ConfigParsingError(error.into()))?;
    let sends_email = !matches!(email.client_config, EmailClientConfigs::NoEmailClient);
    if sends_email && email.sender_email.peek().trim().is_empty() {
        return Err(errors::ConfigurationError::ConfigParsingError(
            "email.sender_email must be set when an email client is active".into(),
        ));
    }
    Ok(())
}

impl Settings<SecuredSecret> {
    pub fn new() -> errors::ObservabilityResult<Self> {
        Self::with_config_path(None)
    }

    pub fn with_config_path(
        explicit_config_path: Option<PathBuf>,
    ) -> errors::ObservabilityResult<Self> {
        let environment = env::which();
        let config_path = explicit_config_path
            .unwrap_or_else(|| router_env::Config::get_config_directory().join(CONFIG_FILE_NAME));
        let config = router_env::Config::builder(&environment.to_string())
            .change_context(errors::ConfigurationError::ConfigurationError)?
            .add_source(File::from(config_path).required(false))
            .add_source(
                Environment::with_prefix("OBSERVABILITY")
                    .try_parsing(true)
                    .separator("__")
                    .list_separator(",")
                    .with_list_parse_key("log.telemetry.route_to_trace"),
            )
            .build()
            .change_context(errors::ConfigurationError::ConfigurationError)?;

        // The logger may not yet be initialized when constructing the application configuration
        #[allow(clippy::print_stderr)]
        serde_path_to_error::deserialize(config)
            .inspect_err(|error| {
                logger::error!(%error, "Unable to deserialize application configuration");
                eprintln!("Unable to deserialize application configuration: {error}");
            })
            .attach_printable("Unable to deserialize application configuration")
            .change_context(errors::ConfigurationError::ConfigurationError)
    }

    pub fn validate(&self) -> Result<(), errors::ConfigurationError> {
        self.server.validate()?;
        self.database.get_inner().validate()?;
        self.auth.get_inner().validate()?;
        self.chat.get_inner().validate()?;
        validate_email(&self.email)?;
        self.metrics.get_inner().validate()?;
        self.secrets_management
            .validate()
            .map_err(|error| errors::ConfigurationError::ConfigParsingError(error.into()))
    }
}
