use std::path::PathBuf;

use config::{Environment, File};
use error_stack::ResultExt;
use external_services::managers::secrets_management::SecretsManagementConfig;
use hyperswitch_interfaces::secrets_interface::secret_state::{
    SecretState, SecretStateContainer, SecuredSecret,
};
use hyperswitch_masking::{PeekInterface, Secret};
use router_env::{config::Log, env, logger};
use serde::Deserialize;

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
}

impl AuthSettings {
    pub fn validate(&self) -> Result<(), errors::ConfigurationError> {
        if self.internal_api_key.peek().trim().is_empty() {
            return Err(errors::ConfigurationError::ConfigParsingError(
                "auth internal_api_key must not be empty".into(),
            ));
        }
        Ok(())
    }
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
        self.secrets_management
            .validate()
            .map_err(|error| errors::ConfigurationError::ConfigParsingError(error.into()))
    }
}
