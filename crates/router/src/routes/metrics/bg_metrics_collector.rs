use std::sync::Arc;

use common_utils::tasks::TaskRegistry;
use router_env::logger;
use storage_impl::redis::cache::Caches;

const DEFAULT_BG_METRICS_COLLECTION_INTERVAL_IN_SECS: u16 = 15;

pub async fn spawn_metrics_collector(
    metrics_collection_interval_in_secs: Option<u16>,
    caches: Arc<Caches>,
    task_registry: &TaskRegistry,
) {
    let metrics_collection_interval = metrics_collection_interval_in_secs
        .unwrap_or(DEFAULT_BG_METRICS_COLLECTION_INTERVAL_IN_SECS);

    let registration = task_registry
        .spawn_restarting(
            common_utils::tasks::TaskId::BgMetricsCollector,
            None,
            move |_context| {
                let caches = Arc::clone(&caches);
                async move {
                    loop {
                        for instance in caches.all() {
                            instance.record_size_metrics().await
                        }

                        tokio::time::sleep(std::time::Duration::from_secs(
                            metrics_collection_interval.into(),
                        ))
                        .await
                    }
                }
            },
        )
        .await;
    if let Err(error) = registration {
        logger::error!(?error, "Failed to register the cache metrics collector");
    }
}
