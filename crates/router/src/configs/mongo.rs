//! Start-up work for the `mongo` feature, done before the first database connection is opened:
//! hand the MongoDB URL to the connection, and prepare the database of every schema the stores
//! will use.

use common_utils::errors::CustomResult;
use diesel_models::mongo_interface;
use error_stack::ResultExt;
use hyperswitch_interfaces::secrets_interface::{
    secret_state::RawSecret, SecretManagementInterface,
};
use hyperswitch_masking::{ExposeInterface, Secret};
use router_env::logger;

use crate::{core::configs::payment_callback::PaymentCallbackConfig, settings::Settings};

/// Overrides the `payment_callback` value stored in a database that has none.
const PAYMENT_CALLBACK_VARIABLE: &str = "MONGO_INTERFACE_SEED_PAYMENT_CALLBACK";
/// The `payment_callback` value for a new database: no older payment flows exist to allow for.
const PAYMENT_CALLBACK_FOR_NEW_DATABASE: &str = r#"{"mode":"enforced"}"#;

#[derive(Debug, thiserror::Error)]
pub enum MongoSetupError {
    #[error("Failed to decrypt the MongoDB URL")]
    Url,
    #[error("Failed to prepare the MongoDB database of schema `{schema}`")]
    Prepare { schema: String },
    #[error("The task preparing MongoDB did not finish")]
    Interrupted,
}

/// Makes MongoDB ready for the stores.
///
/// The URL is a secret like the PostgreSQL password, so where secrets arrive encrypted it is
/// decrypted the same way. Each schema is its own MongoDB database, and a connection refuses one
/// that was not prepared, so every tenant schema and the global one is prepared here: its indexes
/// are built, and the `payment_callback` config row, which the server checks for before it
/// starts, is stored where a new database has none.
pub async fn prepare(
    conf: &Settings<RawSecret>,
    secret_management_client: &dyn SecretManagementInterface,
) -> CustomResult<(), MongoSetupError> {
    if let Ok(stored) = std::env::var(mongo_interface::connection::URL_VARIABLE) {
        // A URL names its scheme. A value that does not is the URL as the secret manager keeps it.
        let url = if stored.contains("://") {
            stored
        } else {
            secret_management_client
                .get_secret(Secret::new(stored))
                .await
                .change_context(MongoSetupError::Url)?
                .expose()
        };
        mongo_interface::set_url(url.trim().to_string());
    }

    let multitenancy = &conf.multitenancy;
    let mut schemas = multitenancy
        .get_tenants()
        .values()
        .flat_map(|tenant| [tenant.schema.clone(), tenant.accounts_schema.clone()])
        .chain([multitenancy.global_tenant.schema.clone()])
        .collect::<Vec<_>>();
    schemas.sort();
    schemas.dedup();

    let payment_callback = std::env::var(PAYMENT_CALLBACK_VARIABLE)
        .unwrap_or_else(|_| PAYMENT_CALLBACK_FOR_NEW_DATABASE.to_string());
    let configs = vec![(PaymentCallbackConfig::KEY.to_string(), payment_callback)];

    // The MongoDB driver in use is a blocking one.
    tokio::task::spawn_blocking(move || {
        for schema in schemas {
            let (prepared, stored) = mongo_interface::prepare_schema(&schema, &configs)
                .change_context(MongoSetupError::Prepare {
                    schema: schema.clone(),
                })?;
            logger::info!(
                schema,
                database = prepared.database,
                unique_indexes = prepared.unique_indexes,
                other_indexes = prepared.other_indexes,
                configs_stored = ?stored,
                "Prepared a MongoDB database"
            );
        }
        Ok(())
    })
    .await
    .change_context(MongoSetupError::Interrupted)?
}
