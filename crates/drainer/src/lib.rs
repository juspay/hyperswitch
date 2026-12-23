mod connection;
pub mod errors;
mod handler;
mod health_check;
pub mod logger;
pub(crate) mod metrics;
mod query;
pub mod services;
pub mod settings;
mod stream;
mod types;
mod utils;
use std::{collections::HashMap, sync::Arc};
mod secrets_transformers;

use actix_web::dev::Server;
use common_utils::{id_type, signals::get_allowed_signals};
use diesel_models::kv;
use error_stack::ResultExt;
use hyperswitch_interfaces::secrets_interface::secret_state::RawSecret;
use router_env::{instrument, tracing};
use tokio::sync::mpsc;

pub(crate) type Settings = settings::Settings<RawSecret>;

use crate::{
    connection::pg_connection, services::Store, settings::DrainerSettings, types::StreamData,
};

pub async fn start_drainer(
    stores: HashMap<id_type::TenantId, Arc<Store>>,
    conf: DrainerSettings,
    task_registry: common_utils::tasks::TaskRegistry,
) -> errors::DrainerResult<()> {
    let drainer_handler = handler::Handler::from_conf(conf, stores, task_registry.clone());

    let (tx, rx) = mpsc::channel::<()>(1);

    let signal = get_allowed_signals().change_context(errors::DrainerError::SignalError(
        "Failed while getting allowed signals".to_string(),
    ))?;
    let handle = signal.handle();
    let task_handle = common_utils::tasks::spawn_awaited(common_utils::signals::signal_handler(
        signal,
        tx.clone(),
    ));

    let handler_clone = drainer_handler.clone();

    // If the shutdown listener dies, graceful shutdown silently degrades to a
    // hard kill; registering it at least makes that visible.
    if let Err(error) = task_registry
        .spawn_reporting(common_utils::tasks::TaskId::ShutdownListener, async move {
            handler_clone.shutdown_listener(rx).await
        })
        .await
    {
        logger::error!(?error, "Failed to register the shutdown listener");
    }

    // A critical background task dying escalates to a graceful drainer
    // shutdown through the same channel the signal handler uses.
    let escalation_registry = task_registry.clone();
    let escalation_tx = tx.clone();
    common_utils::tasks::spawn_detached(
        common_utils::tasks::DetachedTaskId::TaskEscalationListener,
        async move {
            escalation_registry.escalated().await;
            logger::error!("A critical background task died; shutting the drainer down");
            let _ = escalation_tx.send(()).await.map_err(|err| {
                logger::error!("Failed to send signal to the shutdown channel {err}")
            });
        },
    );

    drainer_handler.spawn_error_handlers(tx).await?;
    drainer_handler.spawn().await?;

    handle.close();
    let _ = task_handle
        .await
        .map_err(|err| logger::error!("Failed while joining signal handler: {:?}", err));

    Ok(())
}

pub async fn start_web_server(
    conf: Settings,
    stores: HashMap<id_type::TenantId, Arc<Store>>,
) -> Result<Server, errors::DrainerError> {
    let server = conf.server.clone();
    let web_server = actix_web::HttpServer::new(move || {
        actix_web::App::new().service(health_check::Health::server(conf.clone(), stores.clone()))
    })
    .bind((server.host.as_str(), server.port))?
    .run();
    let _ = web_server.handle();

    Ok(web_server)
}
