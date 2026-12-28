use actix_web::{web, Scope};
use api_models::errors::types::ApiErrorResponse;
use common_utils::errors::ErrorSwitch;
use hyperswitch_interfaces::secrets_interface::secret_state::RawSecret;
use router_env::logger;

use super::{
    alert_action, alert_occurrence, alert_rules, alerts_info, blacklist, dictionary, health,
    lifecycle_events, metadata, metrics, monitoring, notify, rule_toggles, thresholds,
};
use crate::{db::Store, errors::alert_manager::AlertManagerError, settings::Settings};

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub conf: Settings<RawSecret>,
}

pub struct Health;

impl Health {
    pub fn server(state: AppState) -> Scope {
        web::scope("/health")
            .app_data(web::Data::new(state))
            .service(web::resource("").route(web::get().to(health::get_health)))
    }
}

pub struct Alerts;

impl Alerts {
    pub fn server(state: AppState) -> Scope {
        web::scope("/alerts")
            .app_data(web::Data::new(state))
            .app_data(json_config())
            .service(
                web::resource("/blacklist")
                    .route(web::get().to(blacklist::list))
                    .route(web::post().to(blacklist::upsert))
                    .route(web::delete().to(blacklist::delete)),
            )
            .service(
                web::resource("/dictionary")
                    .route(web::get().to(dictionary::list))
                    .route(web::put().to(dictionary::upsert)),
            )
            .service(
                web::resource("/lifecycle_events").route(web::get().to(lifecycle_events::list)),
            )
            .service(
                web::resource("/lifecycle_events/list")
                    .route(web::post().to(lifecycle_events::list_by_constraints)),
            )
            .service(
                web::resource("/lifecycle_events/batch")
                    .route(web::post().to(lifecycle_events::replace_batch)),
            )
            .service(web::resource("/metadata").route(web::get().to(metadata::list)))
            .service(
                web::resource("/metadata/list")
                    .route(web::post().to(metadata::list_by_constraints)),
            )
            .service(web::resource("/metadata/{id}").route(web::patch().to(metadata::patch)))
            .service(web::resource("/rule_toggles").route(web::get().to(rule_toggles::list)))
            .service(
                web::resource("/rule_toggles/{rule_id}").route(web::put().to(rule_toggles::set)),
            )
            .service(
                web::scope("/rules")
                    .service(
                        web::resource("").route(web::post().to(alert_rules::create_alert_rule)),
                    )
                    .service(
                        web::resource("/list").route(web::get().to(alert_rules::list_alert_rules)),
                    )
                    .service(
                        web::resource("/{id}")
                            .route(web::get().to(alert_rules::get_alert_rule_by_id))
                            .route(web::put().to(alert_rules::update_alert_rule)),
                    )
                    .service(
                        web::resource("/{id}/datapoints")
                            .route(web::get().to(alert_rules::get_alert_rule_datapoints)),
                    ),
            )
            .service(
                web::scope("/actions")
                    .service(
                        web::resource("").route(web::post().to(alert_action::create_alert_action)),
                    )
                    .service(
                        web::resource("/list")
                            .route(web::get().to(alert_action::list_alert_actions)),
                    )
                    .service(
                        web::resource("/{alert_action_id}")
                            .route(web::get().to(alert_action::get_alert_action_by_id))
                            .route(web::post().to(alert_action::update_alert_action)),
                    ),
            )
            .service(
                web::scope("/occurrences")
                    .service(
                        web::resource("/list")
                            .route(web::post().to(alert_occurrence::list_alert_occurrences)),
                    )
                    .service(
                        web::resource("/{id}")
                            .route(web::get().to(alert_occurrence::get_alert_occurrence_by_id)),
                    ),
            )
            .service(
                web::scope("/labels")
                    .service(web::resource("/list").route(
                        web::get().to(alert_occurrence::list_alert_labels_by_occurrence_id),
                    )),
            )
            .service(
                web::resource("/thresholds")
                    .route(web::get().to(thresholds::list))
                    .route(web::post().to(thresholds::upsert))
                    .route(web::delete().to(thresholds::delete)),
            )
            .service(
                web::scope("/alerts_manager")
                    .service(web::resource("/info").route(web::post().to(alerts_info::create))),
            )
            .service(web::resource("/notify").route(web::post().to(notify::notify)))
            .service(
                web::scope("/metrics").service(
                    web::resource("/run").route(web::post().to(metrics::run_due_alert_rules)),
                ),
            )
    }
}

pub struct Monitoring;

impl Monitoring {
    pub fn server(state: AppState) -> Scope {
        web::scope("/monitoring")
            .app_data(web::Data::new(state))
            .app_data(json_config())
            .service(
                web::resource("/grafana/auth")
                    .route(web::post().to(monitoring::authorize_grafana_user)),
            )
            .service(
                web::resource("/grafana/session/{id}")
                    .route(web::post().to(monitoring::create_grafana_session)),
            )
    }
}

fn json_config() -> web::JsonConfig {
    web::JsonConfig::default().error_handler(|error, _req| {
        logger::warn!(%error, "Request body could not be parsed");
        ErrorSwitch::<ApiErrorResponse>::switch(&AlertManagerError::InvalidRequest).into()
    })
}
