use std::sync::Arc;

use common_utils::{errors::CustomResult, id_type};
#[cfg(all(feature = "kv_store", feature = "postgres"))]
use storage_impl::kv_router_store::KVRouterStore;
use storage_impl::mock_db::MockDb;
#[cfg(all(not(feature = "kv_store"), feature = "postgres"))]
use storage_impl::RouterStore;
use tokio::sync::mpsc;

use super::env::logger::error;
pub use crate::{
    configs::settings::SchedulerSettings,
    consumer::{self, workflows},
    db::{process_tracker::TrackedProcessTrackerInterface, queue::QueueInterface},
    errors,
    flow::SchedulerFlow,
    producer,
};

#[cfg(all(not(feature = "olap"), feature = "postgres"))]
type StoreType = storage_impl::database::store::Store;
#[cfg(all(feature = "olap", feature = "postgres"))]
type StoreType = storage_impl::database::store::ReplicaStore;

#[cfg(all(not(feature = "kv_store"), feature = "postgres"))]
pub type Store = RouterStore<StoreType>;
#[cfg(all(feature = "kv_store", feature = "postgres"))]
pub type Store = KVRouterStore<StoreType>;

pub trait AsSchedulerInterface {
    fn as_scheduler(&self) -> &dyn SchedulerInterface;
}

impl<T: SchedulerInterface> AsSchedulerInterface for T {
    fn as_scheduler(&self) -> &dyn SchedulerInterface {
        self
    }
}

#[async_trait::async_trait]
pub trait SchedulerInterface:
    TrackedProcessTrackerInterface + QueueInterface + AsSchedulerInterface + 'static
{
}

#[cfg(feature = "postgres")]
#[async_trait::async_trait]
impl SchedulerInterface for Store {}

#[async_trait::async_trait]
impl SchedulerInterface for MockDb {}

#[async_trait::async_trait]
pub trait SchedulerAppState: Send + Sync + Clone {
    fn get_tenants(&self) -> Vec<id_type::TenantId>;
    fn get_application_source(&self) -> diesel_models::enums::ApplicationSource;
}
#[async_trait::async_trait]
pub trait SchedulerSessionState: Send + Sync + Clone {
    fn get_application_source(&self) -> diesel_models::enums::ApplicationSource;
    fn get_tenant_id(&self) -> &id_type::TenantId;
    fn get_db(&self) -> Box<dyn SchedulerInterface>;
    fn get_request_id(&self) -> Option<router_env::RequestId>;
    fn add_request_id(&mut self, request_id: router_env::RequestId);
}
pub async fn start_process_tracker<
    T: SchedulerAppState + 'static,
    U: SchedulerSessionState + 'static,
    F,
>(
    state: &T,
    scheduler_flow: SchedulerFlow,
    scheduler_settings: Arc<SchedulerSettings>,
    channel: (mpsc::Sender<()>, mpsc::Receiver<()>),
    runner_from_task: impl workflows::ProcessTrackerWorkflows<U> + 'static + Copy + std::fmt::Debug,
    app_state_to_session_state: F,
) -> CustomResult<(), errors::ProcessTrackerError>
where
    F: Fn(&T, &id_type::TenantId) -> CustomResult<U, errors::ProcessTrackerError>,
{
    match scheduler_flow {
        SchedulerFlow::Producer => {
            producer::start_producer(
                state,
                scheduler_settings,
                channel,
                app_state_to_session_state,
            )
            .await?
        }
        SchedulerFlow::Consumer => {
            consumer::start_consumer(
                state,
                scheduler_settings,
                runner_from_task,
                channel,
                app_state_to_session_state,
            )
            .await?
        }
        SchedulerFlow::Cleaner => {
            error!("This flow has not been implemented yet!");
        }
    }
    Ok(())
}
