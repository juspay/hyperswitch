#[cfg(feature = "olap")]
use analytics::health_check::HealthCheck;
#[cfg(feature = "dynamic_routing")]
use api_models::health_check::HealthCheckMap;
use api_models::health_check::HealthState;
use common_utils::types::keymanager::KeyManagerState;
use error_stack::{report, ResultExt};
#[cfg(feature = "email")]
use external_services::email::EmailClientConfigs;
use external_services::file_storage::FileStorageConfig;
use router_env::logger;

use crate::{
    consts,
    core::errors::{self, CustomResult},
    events::EventsHandler,
    routes::app,
    services::api as services,
};

#[async_trait::async_trait]
pub trait HealthCheckInterface {
    async fn health_check_db(&self) -> CustomResult<HealthState, errors::HealthCheckDBError>;
    async fn health_check_redis(&self) -> CustomResult<HealthState, errors::HealthCheckRedisError>;
    async fn health_check_locker(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckLockerError>;
    async fn health_check_outgoing(&self)
        -> CustomResult<HealthState, errors::HealthCheckOutGoing>;
    #[cfg(feature = "olap")]
    async fn health_check_analytics(&self)
        -> CustomResult<HealthState, errors::HealthCheckDBError>;

    #[cfg(feature = "olap")]
    async fn health_check_opensearch(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckDBError>;

    #[cfg(feature = "dynamic_routing")]
    async fn health_check_grpc(
        &self,
    ) -> CustomResult<HealthCheckMap, errors::HealthCheckGRPCServiceError>;

    #[cfg(feature = "dynamic_routing")]
    async fn health_check_decision_engine(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckDecisionEngineError>;

    async fn health_check_unified_connector_service(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckUnifiedConnectorServiceError>;

    async fn health_check_kafka(&self) -> CustomResult<HealthState, errors::HealthCheckKafkaError>;

    async fn health_check_superposition(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckSuperpositionError>;

    async fn health_check_encryption_service(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckEncryptionServiceError>;

    async fn health_check_file_storage(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckFileStorageError>;

    async fn health_check_email(&self) -> CustomResult<HealthState, errors::HealthCheckEmailError>;

    async fn health_check_process_tracker(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckProcessTrackerError>;

    async fn health_check_identity_provider(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckIdentityProviderError>;
}

#[async_trait::async_trait]
impl HealthCheckInterface for app::SessionState {
    async fn health_check_db(&self) -> CustomResult<HealthState, errors::HealthCheckDBError> {
        let db = &*self.store;
        db.health_check_db().await?;
        Ok(HealthState::Running)
    }

    async fn health_check_redis(&self) -> CustomResult<HealthState, errors::HealthCheckRedisError> {
        let db = &*self.store;
        let redis_conn = db
            .get_redis_conn()
            .change_context(errors::HealthCheckRedisError::RedisConnectionError)?;

        redis_conn
            .serialize_and_set_key_with_expiry(&"test_key".into(), "test_value", 30)
            .await
            .change_context(errors::HealthCheckRedisError::SetFailed)?;

        logger::debug!("Redis set_key was successful");

        redis_conn
            .get_key::<()>(&"test_key".into())
            .await
            .change_context(errors::HealthCheckRedisError::GetFailed)?;

        logger::debug!("Redis get_key was successful");

        redis_conn
            .delete_key(&"test_key".into())
            .await
            .change_context(errors::HealthCheckRedisError::DeleteFailed)?;

        logger::debug!("Redis delete_key was successful");

        Ok(HealthState::Running)
    }

    async fn health_check_locker(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckLockerError> {
        let locker = &self.conf.locker;
        if locker.locker_enabled && !locker.mock_locker {
            let mut url = locker.host.to_owned();
            url.push_str(consts::LOCKER_HEALTH_CALL_PATH);
            let request = services::Request::new(services::Method::Get, &url);
            services::call_connector_api(self, request, "health_check_for_locker", None)
                .await
                .change_context(errors::HealthCheckLockerError::FailedToCallLocker)?
                .map_err(|_| {
                    error_stack::report!(errors::HealthCheckLockerError::FailedToCallLocker)
                })?;
            Ok(HealthState::Running)
        } else {
            Ok(HealthState::NotApplicable)
        }
    }

    #[cfg(feature = "olap")]
    async fn health_check_analytics(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckDBError> {
        let analytics = &self.pool;
        match analytics {
            analytics::AnalyticsProvider::Sqlx(client) => client
                .deep_health_check()
                .await
                .change_context(errors::HealthCheckDBError::SqlxAnalyticsError),
            analytics::AnalyticsProvider::Clickhouse(client) => client
                .deep_health_check()
                .await
                .change_context(errors::HealthCheckDBError::ClickhouseAnalyticsError),
            analytics::AnalyticsProvider::CombinedCkh(sqlx_client, ckh_client) => {
                sqlx_client
                    .deep_health_check()
                    .await
                    .change_context(errors::HealthCheckDBError::SqlxAnalyticsError)?;
                ckh_client
                    .deep_health_check()
                    .await
                    .change_context(errors::HealthCheckDBError::ClickhouseAnalyticsError)
            }
            analytics::AnalyticsProvider::CombinedSqlx(sqlx_client, ckh_client) => {
                sqlx_client
                    .deep_health_check()
                    .await
                    .change_context(errors::HealthCheckDBError::SqlxAnalyticsError)?;
                ckh_client
                    .deep_health_check()
                    .await
                    .change_context(errors::HealthCheckDBError::ClickhouseAnalyticsError)
            }
        }?;

        Ok(HealthState::Running)
    }

    #[cfg(feature = "olap")]
    async fn health_check_opensearch(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckDBError> {
        if let Some(client) = self.opensearch_client.as_ref() {
            client
                .deep_health_check()
                .await
                .change_context(errors::HealthCheckDBError::OpensearchError)?;
            Ok(HealthState::Running)
        } else {
            Ok(HealthState::NotApplicable)
        }
    }

    async fn health_check_outgoing(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckOutGoing> {
        let request = services::Request::new(
            services::Method::Get,
            &self.conf.health_check.outgoing_call_url,
        );
        services::call_connector_api(self, request, "outgoing_health_check", None)
            .await
            .map_err(|err| errors::HealthCheckOutGoing::OutGoingFailed {
                message: err.to_string(),
            })?
            .map_err(|err| errors::HealthCheckOutGoing::OutGoingFailed {
                message: format!(
                    "Got a non 200 status while making outgoing request. Error {:?}",
                    err.response
                ),
            })?;

        logger::debug!("Outgoing request successful");
        Ok(HealthState::Running)
    }

    #[cfg(feature = "dynamic_routing")]
    async fn health_check_grpc(
        &self,
    ) -> CustomResult<HealthCheckMap, errors::HealthCheckGRPCServiceError> {
        let health_client = &self.grpc_client.health_client;
        let grpc_config = &self.conf.grpc_client;

        let health_check_map = health_client
            .perform_health_check(grpc_config)
            .await
            .change_context(errors::HealthCheckGRPCServiceError::FailedToCallService)?;

        logger::debug!("Health check successful");
        Ok(health_check_map)
    }

    #[cfg(feature = "dynamic_routing")]
    async fn health_check_decision_engine(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckDecisionEngineError> {
        if self.conf.open_router.dynamic_routing_enabled {
            let url = format!("{}/{}", self.conf.open_router.url, "health");
            let request = services::Request::new(services::Method::Get, &url);
            let _ = services::call_connector_api(
                self,
                request,
                "health_check_for_decision_engine",
                None,
            )
            .await
            .change_context(
                errors::HealthCheckDecisionEngineError::FailedToCallDecisionEngineService,
            )?;

            logger::debug!("Decision engine health check successful");
            Ok(HealthState::Running)
        } else {
            logger::debug!("Decision engine health check not applicable");
            Ok(HealthState::NotApplicable)
        }
    }

    async fn health_check_unified_connector_service(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckUnifiedConnectorServiceError> {
        // TODO: remove this fallback once `health_check.proto` is compiled unconditionally.
        //
        // The `grpc.health.v1` stubs are generated inside the `dynamic_routing` block of
        // `external_services/build.rs`. Without that feature there is no health client to call, so
        // this reports only whether the client was configured, which is the behaviour that
        // preceded the gRPC health check.
        //
        // The coupling is incidental: dynamic routing was the only consumer of the health proto
        // when it was introduced. Compiling it unconditionally is deliberately left to a separate
        // change, because it modifies build configuration shared with three other protos and the
        // `deja_dynamic_routing_descriptor` that the deja boundary decodes at runtime.
        //
        // Release builds enable `dynamic_routing`, so deployed environments perform the real
        // check. Local `cargo run` does not, which is the gap this TODO tracks.
        #[cfg(not(feature = "dynamic_routing"))]
        {
            return Ok(match self.grpc_client.unified_connector_service_client {
                Some(_) => {
                    logger::debug!("Unified Connector Service client is configured and available");
                    HealthState::Running
                }
                None => {
                    logger::debug!("Unified Connector Service client not configured");
                    HealthState::NotApplicable
                }
            });
        }

        #[cfg(feature = "dynamic_routing")]
        match &self.grpc_client.unified_connector_service_client {
            Some(ucs_client) => {
                let serving = ucs_client
                    .health_check()
                    .await
                    .map_err(|status| {
                        logger::error!(
                            grpc_code = ?status.code(),
                            grpc_message = %status.message(),
                            "Unified Connector Service gRPC health check failed"
                        );
                        error_stack::report!(
                            errors::HealthCheckUnifiedConnectorServiceError::FailedToCallUnifiedConnectorService
                        )
                    })?;
                if serving {
                    logger::debug!("Unified Connector Service reported SERVING");
                    Ok(HealthState::Running)
                } else {
                    logger::error!("Unified Connector Service reported NOT_SERVING");
                    Err(error_stack::report!(
                        errors::HealthCheckUnifiedConnectorServiceError::FailedToCallUnifiedConnectorService
                    ))
                }
            }
            None => {
                logger::debug!("Unified Connector Service client not configured");
                Ok(HealthState::NotApplicable)
            }
        }
    }

    async fn health_check_kafka(&self) -> CustomResult<HealthState, errors::HealthCheckKafkaError> {
        match &self.event_handler {
            EventsHandler::Kafka(producer) => {
                producer
                    .health_check(consts::DEEP_HEALTH_CHECK_TIMEOUT)
                    .await
                    .change_context(errors::HealthCheckKafkaError::FailedToFetchMetadata)?;
                Ok(HealthState::Running)
            }
            EventsHandler::Logs(_) => Ok(HealthState::NotApplicable),
        }
    }

    async fn health_check_superposition(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckSuperpositionError> {
        self.superposition_service
            .health_check()
            .await
            .change_context(errors::HealthCheckSuperpositionError::FailedToCallSuperposition)?;
        Ok(HealthState::Running)
    }

    async fn health_check_encryption_service(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckEncryptionServiceError> {
        if !self.conf.key_manager.get_inner().enabled {
            return Ok(HealthState::NotApplicable);
        }
        let key_manager_state = KeyManagerState::from(self);
        common_utils::keymanager::health_check(&key_manager_state)
            .await
            .change_context(
                errors::HealthCheckEncryptionServiceError::FailedToCallEncryptionService,
            )?;
        Ok(HealthState::Running)
    }

    async fn health_check_file_storage(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckFileStorageError> {
        if matches!(self.conf.file_storage, FileStorageConfig::FileSystem) {
            return Ok(HealthState::NotApplicable);
        }
        self.file_storage_client
            .health_check()
            .await
            .change_context(errors::HealthCheckFileStorageError::FailedToReachStorage)?;
        Ok(HealthState::Running)
    }

    async fn health_check_email(&self) -> CustomResult<HealthState, errors::HealthCheckEmailError> {
        // Only SES is checked; SMTP and the no-op client report not applicable
        #[cfg(feature = "email")]
        {
            if !matches!(
                self.conf.email.client_config,
                EmailClientConfigs::Ses { .. }
            ) {
                return Ok(HealthState::NotApplicable);
            }
            self.email_client
                .health_check(self.conf.proxy.https_url.as_ref())
                .await
                .change_context(errors::HealthCheckEmailError::FailedToReachEmailService)?;
            Ok(HealthState::Running)
        }

        #[cfg(not(feature = "email"))]
        {
            Ok(HealthState::NotApplicable)
        }
    }

    async fn health_check_process_tracker(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckProcessTrackerError> {
        let config = &self.conf.health_check;
        let targets = [
            ("producer", config.scheduler_producer_url.as_ref()),
            ("consumer", config.scheduler_consumer_url.as_ref()),
        ];

        let mut checked = false;
        for (service, url) in targets {
            let Some(url) = url else { continue };
            call_health_endpoint(self, url, "health_check_for_scheduler")
                .await
                .map_err(|message| {
                    report!(
                        errors::HealthCheckProcessTrackerError::FailedToCallScheduler {
                            service,
                            message,
                        }
                    )
                })?;
            checked = true;
        }

        Ok(if checked {
            HealthState::Running
        } else {
            HealthState::NotApplicable
        })
    }

    async fn health_check_identity_provider(
        &self,
    ) -> CustomResult<HealthState, errors::HealthCheckIdentityProviderError> {
        let proxy = &self.conf.proxy;
        let Some(url) = self.conf.health_check.identity_provider_url.as_ref() else {
            return Ok(HealthState::NotApplicable);
        };
        // The check is about the proxy allowing the IdP's domain, so it needs a proxy
        if proxy.http_url.is_none() && proxy.https_url.is_none() {
            return Ok(HealthState::NotApplicable);
        }
        call_health_endpoint(self, url, "health_check_for_identity_provider")
            .await
            .map_err(|message| {
                report!(
                    errors::HealthCheckIdentityProviderError::FailedToReachIdentityProvider {
                        message
                    }
                )
            })?;
        Ok(HealthState::Running)
    }
}

/// GETs `url` with the connector HTTP client, so `[proxy]` and `bypass_proxy_hosts` apply.
/// Fails on a timeout, a transport error or a non-success status.
async fn call_health_endpoint(
    state: &app::SessionState,
    url: &str,
    flow: &str,
) -> Result<(), String> {
    let request = services::Request::new(services::Method::Get, url);
    match services::call_connector_api(
        state,
        request,
        flow,
        Some(consts::DEEP_HEALTH_CHECK_TIMEOUT.as_secs()),
    )
    .await
    {
        Err(error) => Err(error.to_string()),
        Ok(Err(response)) => Err(format!("status {}", response.status_code)),
        Ok(Ok(_)) => Ok(()),
    }
}
