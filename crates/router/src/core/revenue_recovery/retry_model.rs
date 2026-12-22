pub mod models;
pub mod types;

use api_models::enums::RevenueRecoveryAlgorithmType;
use common_utils::errors::CustomResult;
use diesel_models::types::PaymentRevenueRecoveryMetadata;
use hyperswitch_domain_models::{
    payments::PaymentIntent, revenue_recovery::retry_stats_cluster_key::RetryStatsClusterKey,
};
use router_env::logger;
use scheduler::{errors, utils as scheduler_utils};
use time::PrimitiveDateTime;

use self::{
    models::get_retry_model,
    types::{
        ladder::{
            FallbackTime, FinalDecision, ScheduleDecision, ScheduleSource, StaticLadderProgress,
            StaticLadderRole, StaticLadderTime,
        },
        model::{
            ClusterStats, ModelDecision, ModelTime, RetryModel, RetryModelInputs,
            RetryModelSelection, RetryModelSettings, SelectedRetryModel,
        },
        timing::{RetryTiming, RetryTimingParams},
    },
};
use crate::{
    core::{
        configs::dimension_state::{
            self, DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
            DimensionsWithProcessorMerchantIdAndConnector,
        },
        revenue_recovery::{retry_stats::events::get_cluster_key_for_card, tokens},
    },
    db::StorageInterface,
    routes::{metrics, SessionState},
    types::transformers::ForeignFrom,
};

/// When the next retry of an invoice runs, under the retry algorithm of its profile.
pub(crate) async fn get_retry_timing(
    state: &SessionState,
    params: RetryTimingParams<'_>,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
) -> CustomResult<RetryTiming, errors::ProcessTrackerError> {
    match params.retry_algorithm_type {
        RevenueRecoveryAlgorithmType::Monitoring => {
            logger::error!("Monitoring type found for Revenue Recovery retry payment");
            Ok(RetryTiming::NoRetries)
        }

        RevenueRecoveryAlgorithmType::Cascading => {
            Ok(get_cascading_retry_timing(state, dimensions, params.retry_count).await)
        }

        RevenueRecoveryAlgorithmType::Smart => {
            let recovery_metadata = get_invoice_recovery_metadata(params.payment_intent);

            match select_retry_model(state, &params, recovery_metadata, dimensions).await {
                RetryModelSelection::Decider => Ok(RetryTiming::Decider),
                RetryModelSelection::Model(selected_model) => {
                    Box::pin(get_model_retry_timing(
                        state,
                        &params,
                        recovery_metadata,
                        dimensions,
                        selected_model,
                    ))
                    .await
                }
            }
        }
    }
}

/// The invoice's recovery metadata, read once for every step of the Smart flow.
fn get_invoice_recovery_metadata(
    payment_intent: &PaymentIntent,
) -> Option<&PaymentRevenueRecoveryMetadata> {
    payment_intent
        .feature_metadata
        .as_ref()
        .and_then(|feature_metadata| feature_metadata.payment_revenue_recovery_metadata.as_ref())
}

/// The cascading ladder's time for the invoice's retry count.
async fn get_cascading_retry_timing(
    state: &SessionState,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
    retry_count: u32,
) -> RetryTiming {
    let schedule_time = get_schedule_time_to_retry_mit_payments(
        state.store.as_ref(),
        state.superposition_service.as_ref(),
        dimensions,
        retry_count,
    )
    .await;

    match schedule_time {
        Some(time) => RetryTiming::At {
            retry_time: time,
            next_static_ladder_progress: None,
            retry_algorithm: None,
            assigned_ab_algorithm: None,
        },
        None => {
            logger::info!(retry_count, "Retry ladder exhausted for this invoice");
            RetryTiming::LadderExhausted
        }
    }
}

/// What gives the invoice its retry time under the Smart algorithm: the arm saved on the invoice
/// under A/B routing, the baseline model when only adaptive retry is on, and the decider, card by
/// card, when neither is.
async fn select_retry_model(
    state: &SessionState,
    params: &RetryTimingParams<'_>,
    recovery_metadata: Option<&PaymentRevenueRecoveryMetadata>,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
) -> RetryModelSelection {
    let is_adaptive_retry_enabled = dimensions
        .get_adaptive_retry_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;
    let ab_dimensions = get_ab_routing_dimensions(params);
    let is_ab_routing_enabled = ab_dimensions
        .get_revenue_recovery_ab_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;

    match (is_ab_routing_enabled, is_adaptive_retry_enabled) {
        (true, _) => {
            let assigned_ab_algorithm =
                get_or_assign_ab_algorithm(state, params, recovery_metadata, &ab_dimensions).await;
            RetryModelSelection::Model(SelectedRetryModel::Assigned(assigned_ab_algorithm))
        }
        (false, true) => RetryModelSelection::Model(SelectedRetryModel::Unenrolled),
        (false, false) => RetryModelSelection::Decider,
    }
}

/// The dimensions A/B routing is configured under.
fn get_ab_routing_dimensions(
    params: &RetryTimingParams<'_>,
) -> DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId {
    dimension_state::Dimensions::new()
        .with_processor_merchant_id(params.payment_intent.merchant_id.clone().into())
        .with_provider_merchant_id(params.provider_merchant_id.clone())
        .with_organization_id(params.payment_intent.organization_id.clone())
        .with_profile_id(params.payment_intent.profile_id.clone())
}

/// The arm saved on the invoice, or one assigned and saved now when it has none, so that every
/// later retry replays it. Resolved before the model runs, so a just-assigned invoice takes the
/// same path as every other.
async fn get_or_assign_ab_algorithm(
    state: &SessionState,
    params: &RetryTimingParams<'_>,
    recovery_metadata: Option<&PaymentRevenueRecoveryMetadata>,
    ab_dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
) -> common_enums::RevenueRecoveryABAlgorithm {
    let payment_intent = params.payment_intent;
    let saved_ab_algorithm =
        recovery_metadata.and_then(|metadata| metadata.revenue_recovery_ab_routing);

    logger::info!(
        payment_id = %payment_intent.id.get_string_repr(),
        algorithm = ?saved_ab_algorithm,
        "A/B routing read the retry implementation assigned to this invoice"
    );

    match saved_ab_algorithm {
        Some(saved_ab_algorithm) => saved_ab_algorithm,
        None => {
            metrics::REVENUE_RECOVERY_AB_UNASSIGNED_ALGORITHM.add(1, &[]);
            let feature_metadata = payment_intent
                .feature_metadata
                .as_ref()
                .map(api_models::payments::FeatureMetadata::foreign_from);

            super::assign_and_record_ab_routing(
                state,
                &payment_intent.id,
                feature_metadata,
                params.merchant_context,
                ab_dimensions,
            )
            .await
        }
    }
}

/// The time from the invoice's retry model, or from the cascading ladder when the model has none.
/// The fallback is the same for every model, so enrolling an invoice never changes whether it is
/// retried at all.
async fn get_model_retry_timing(
    state: &SessionState,
    params: &RetryTimingParams<'_>,
    recovery_metadata: Option<&PaymentRevenueRecoveryMetadata>,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
    selected_model: SelectedRetryModel,
) -> CustomResult<RetryTiming, errors::ProcessTrackerError> {
    let model = get_retry_model(selected_model);
    let model_label = selected_model.label();
    let ladder_role = model.static_ladder_role();
    let queried_rung = params.static_ladder_progress.next_rung();

    let card_failure =
        get_invoice_card_failure(state, params.payment_intent, recovery_metadata).await;
    let cluster_stats = find_cluster_stats(state, params, &card_failure, &model_label).await;
    let static_time = match ladder_role {
        StaticLadderRole::Standby => StaticLadderTime::NotConsulted,
        StaticLadderRole::Ceiling => {
            get_static_ladder_time(state, params, dimensions, queried_rung).await
        }
    };

    let settings = get_retry_model_settings(state);
    let answer = model.decide_retry_time(&RetryModelInputs {
        stats: &cluster_stats,
        static_time,
        static_ladder_progress: params.static_ladder_progress,
        remaining_grace_days: params.remaining_grace_days,
        remaining_budget: params.remaining_budget,
        settings,
    });

    // A model logs why it declined at debug, which is off in production. Log the decline once here
    // at info so the rate is visible. A card without stats is logged where its lookup ran.
    if let (ClusterStats::Found(_), ModelTime::Declined(decline_reason)) =
        (&cluster_stats, answer.model_time)
    {
        logger::info!(
            ?decline_reason,
            error_code = ?card_failure.error_code,
            remaining_grace_days = params.remaining_grace_days,
            remaining_budget = params.remaining_budget,
            algorithm = %model_label,
            "retry model: declined to schedule — falling back to the cascading ladder"
        );
    }

    // The global fallback for everything the model leaves to it, indexed by the invoice's overall
    // retry count.
    let fallback_time = match answer.decision {
        ModelDecision::Scheduled(_) => FallbackTime::NotConsulted,
        ModelDecision::LeftToFallback => {
            get_cascading_fallback_time(state, dimensions, params.retry_count).await
        }
    };

    let final_decision = decide_with_cascading_fallback(
        answer.decision,
        params.static_ladder_progress,
        fallback_time,
    );
    let FinalDecision::Scheduled(decision) = final_decision else {
        logger::error!(
            retry_count = params.retry_count,
            queried_rung = queried_rung,
            ladder_role = ?ladder_role,
            error_code = ?card_failure.error_code,
            invoice_error_code = ?params.prev_attempt_error_code,
            remaining_grace_days = params.remaining_grace_days,
            remaining_budget = params.remaining_budget,
            "No retry time available — every source in play declined and the MIT cascading \
             ladder had nothing left"
        );
        // Counted, not just logged: an arm that loses invoices at a different rate from another
        // is measuring its own drop rate rather than retry quality, and an aggregate count cannot
        // show that.
        metrics::REVENUE_RECOVERY_NO_SCHEDULE_TIME.add(
            1,
            router_env::metric_attributes!(("algorithm", model_label.clone())),
        );
        return Err(errors::ProcessTrackerError::FlowExecutionError {
            flow: "revenue_recovery_no_schedule_time",
        }
        .into());
    };

    let assigned_ab_algorithm = selected_model.assigned_ab_algorithm();
    let is_ab_routing_enabled = assigned_ab_algorithm.is_some();
    logger::info!(
        source = ?decision.source,
        algorithm = %model_label,
        retry_count = params.retry_count,
        ladder_role = ?ladder_role,
        queried_rung = queried_rung,
        model_time = ?answer.model_time,
        static_time = ?static_time,
        fallback_time = ?fallback_time,
        consumed_rungs = decision.next_progress.consumed_rungs,
        error_code = ?card_failure.error_code,
        invoice_error_code = ?params.prev_attempt_error_code,
        remaining_grace_days = params.remaining_grace_days,
        remaining_budget = params.remaining_budget,
        ab_enabled = is_ab_routing_enabled,
        schedule_time = ?decision.schedule_time,
        "Retry decision"
    );

    Ok(RetryTiming::At {
        retry_time: decision.schedule_time,
        next_static_ladder_progress: Some(decision.next_progress),
        retry_algorithm: decision.source.get_retry_algorithm(assigned_ab_algorithm),
        assigned_ab_algorithm,
    })
}

/// The last failure of the invoice's card and the cluster its stats are kept under. Keyed on the
/// invoice's card, as the card the retry is made with is chosen after its time.
struct InvoiceCardFailure {
    error_code: Option<common_enums::StandardisedCode>,
    cluster_key: RetryStatsClusterKey,
}

async fn get_invoice_card_failure(
    state: &SessionState,
    payment_intent: &PaymentIntent,
    recovery_metadata: Option<&PaymentRevenueRecoveryMetadata>,
) -> InvoiceCardFailure {
    let connector_customer_id = payment_intent
        .extract_connector_customer_id_from_payment_intent()
        .ok();
    let invoice_card = recovery_metadata.map(|metadata| {
        metadata
            .billing_connector_payment_details
            .payment_processor_token
            .as_str()
    });
    let error_code = match connector_customer_id.as_deref() {
        Some(connector_customer_id) => {
            let token_owner = tokens::TokenOwner {
                merchant_id: &payment_intent.merchant_id,
                connector_customer_id,
            };
            tokens::find_last_mit_failure(state, &token_owner, invoice_card).await
        }
        None => None,
    }
    .and_then(|failure| failure.standardised_error_code);
    let billing_country = payment_intent.get_billing_country();
    let cluster_key = get_cluster_key_for_card(
        state,
        error_code,
        billing_country,
        &payment_intent.merchant_id,
        connector_customer_id.as_deref(),
        invoice_card,
    )
    .await;

    InvoiceCardFailure {
        error_code,
        cluster_key,
    }
}

/// The success stats a model decides from: those of the card's cluster, or of its standardised
/// error code alone when that cluster has no retry outcomes. A missing cluster and a failed lookup
/// are different problems, so they are logged apart: a cluster with no history yet is the ordinary
/// reason a model has no time.
async fn find_cluster_stats(
    state: &SessionState,
    params: &RetryTimingParams<'_>,
    card_failure: &InvoiceCardFailure,
    model_label: &str,
) -> ClusterStats {
    let Some(error_code) = card_failure.error_code else {
        metrics::REVENUE_RECOVERY_AB_MISSING_ERROR_CODE.add(
            1,
            router_env::metric_attributes!(("algorithm", model_label.to_owned())),
        );
        logger::info!(
            payment_id = %params.payment_intent.id.get_string_repr(),
            algorithm = %model_label,
            "retry model: the invoice's card has no failure with a standardised error code, so \
             the model cannot be consulted — falling back to the cascading ladder"
        );
        return ClusterStats::NoErrorCode;
    };

    let store = state.store.get_revenue_recovery_retry_stats_store();
    let cluster_record = store
        .find_revenue_recovery_retry_stats_by_cluster_key(&card_failure.cluster_key)
        .await
        .unwrap_or_else(|error| {
            logger::error!(
                ?error,
                cluster_key = ?card_failure.cluster_key,
                "retry model: failed to fetch cluster stats"
            );
            metrics::REVENUE_RECOVERY_STATS_LOOKUP_FAILED.add(
                1,
                router_env::metric_attributes!(("cluster", error_code.to_string())),
            );
            None
        })
        .filter(|record| record.stats.has_retry_outcomes());
    let stats_record = match cluster_record {
        Some(record) => Ok(Some(record)),
        None => store
            .find_revenue_recovery_retry_stats_by_error_code(error_code)
            .await
            .map(|record| record.filter(|record| record.stats.has_retry_outcomes())),
    };

    match stats_record {
        Ok(Some(record)) => {
            logger::debug!(
                cluster_key = %record.cluster_key.as_db_string(),
                remaining_grace_days = params.remaining_grace_days,
                remaining_budget = params.remaining_budget,
                "retry model: stats fetched — running the model"
            );
            ClusterStats::Found(Box::new(record))
        }
        Ok(None) => {
            logger::info!(
                ?error_code,
                remaining_grace_days = params.remaining_grace_days,
                remaining_budget = params.remaining_budget,
                "retry model: no retry outcomes recorded for this cluster yet — declining"
            );
            ClusterStats::NothingRecordedYet
        }
        Err(error) => {
            logger::error!(?error, ?error_code, "retry model: failed to fetch stats");
            // Counted apart from the cold-start decline above: that one is expected and shrinks as
            // clusters accumulate history, this one is the store failing and does not.
            metrics::REVENUE_RECOVERY_STATS_LOOKUP_FAILED.add(
                1,
                router_env::metric_attributes!(("cluster", error_code.to_string())),
            );
            ClusterStats::LookupFailed
        }
    }
}

/// The static ladder's time for the queried rung, while the profile's hybrid allowance still has
/// that rung. Rungs run 1..=max.
async fn get_static_ladder_time(
    state: &SessionState,
    params: &RetryTimingParams<'_>,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
    queried_rung: u32,
) -> StaticLadderTime {
    let max_hybrid_cascading_retry_count = dimension_state::Dimensions::new()
        .with_processor_merchant_id(params.payment_intent.merchant_id.clone().into())
        .with_provider_merchant_id(params.provider_merchant_id.clone())
        .with_profile_id(params.payment_intent.profile_id.clone())
        .get_recovery_max_hybrid_cascading_retry_count(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;
    let is_rung_within_hybrid_allowance = queried_rung <= max_hybrid_cascading_retry_count;

    if is_rung_within_hybrid_allowance {
        let static_time = get_schedule_time_to_retry_adaptive_payments(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            dimensions,
            queried_rung,
        )
        .await;

        match static_time {
            Some(static_time) => StaticLadderTime::At(static_time),
            None => StaticLadderTime::NoTimeAtRung,
        }
    } else {
        logger::info!(
            queried_rung,
            max_hybrid_cascading_retry_count,
            "hybrid ladder spent for this invoice — the merchant's configured length is reached, \
             so the model's time stands unbounded"
        );
        StaticLadderTime::HybridAllowanceSpent
    }
}

/// The model tunables of the deployment. Each validates itself and warns on the way past, so a
/// misconfigured deployment is visible rather than silently degraded.
fn get_retry_model_settings(state: &SessionState) -> RetryModelSettings {
    let revenue_recovery_settings = &state.conf.revenue_recovery;

    RetryModelSettings {
        default_retry_hour_utc: revenue_recovery_settings.default_retry_hour_utc.resolve(),
        exploration_floor: revenue_recovery_settings.exploration_floor.resolve(),
        tie_tolerance: revenue_recovery_settings.tie_tolerance.resolve(),
    }
}

/// The cascading ladder's time for the invoice's overall retry count.
async fn get_cascading_fallback_time(
    state: &SessionState,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
    retry_count: u32,
) -> FallbackTime {
    let fallback_time = get_schedule_time_to_retry_mit_payments(
        state.store.as_ref(),
        state.superposition_service.as_ref(),
        dimensions,
        retry_count,
    )
    .await;

    match fallback_time {
        Some(fallback_time) => FallbackTime::At(fallback_time),
        None => FallbackTime::LadderExhausted,
    }
}

/// The model's decision, or the cascading ladder's time when the model left the invoice to it,
/// which leaves the static ladder where it is.
fn decide_with_cascading_fallback(
    model_decision: ModelDecision,
    static_ladder_progress: &StaticLadderProgress,
    fallback_time: FallbackTime,
) -> FinalDecision {
    match (model_decision, fallback_time) {
        (ModelDecision::Scheduled(decision), _) => FinalDecision::Scheduled(decision),
        (ModelDecision::LeftToFallback, FallbackTime::At(fallback_time)) => {
            FinalDecision::Scheduled(ScheduleDecision::keep_rung(
                static_ladder_progress,
                fallback_time,
                ScheduleSource::Fallback,
            ))
        }
        (
            ModelDecision::LeftToFallback,
            FallbackTime::NotConsulted | FallbackTime::LadderExhausted,
        ) => FinalDecision::NoTimeAnywhere,
    }
}

pub(crate) async fn get_schedule_time_to_retry_mit_payments(
    db: &dyn StorageInterface,
    superposition_client: &external_services::superposition::SuperpositionClient,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
    retry_count: u32,
) -> Option<PrimitiveDateTime> {
    let mapping = dimensions
        .get_pt_mapping_pcr_retries(db, superposition_client, None)
        .await;

    let time_delta = scheduler_utils::get_pcr_payments_retry_schedule_time(mapping, retry_count);

    scheduler_utils::get_time_from_delta(time_delta)
}

/// Static ladder time, for the variants that treat the ladder as a ceiling on the model's time.
/// Read at the ladder position rather than the invoice's overall retry count, because
/// `pt_mapping_adaptive_retries` is the mapping built for rung semantics.
pub(crate) async fn get_schedule_time_to_retry_adaptive_payments(
    db: &dyn StorageInterface,
    superposition_client: &external_services::superposition::SuperpositionClient,
    dimensions: &DimensionsWithProcessorMerchantIdAndConnector,
    queried_rung: u32,
) -> Option<PrimitiveDateTime> {
    let mapping = dimensions
        .get_pt_mapping_adaptive_retries(db, superposition_client, None)
        .await;

    let time_delta = scheduler_utils::get_pcr_payments_retry_schedule_time(mapping, queried_rung);

    scheduler_utils::get_time_from_delta(time_delta)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hours` past a fixed epoch, so tests read as a timeline.
    fn at(hours: i64) -> PrimitiveDateTime {
        let epoch = PrimitiveDateTime::new(
            time::Date::from_calendar_date(2026, time::Month::January, 1)
                .expect("valid calendar date"),
            time::Time::MIDNIGHT,
        );
        epoch + time::Duration::hours(hours)
    }

    /// The model's decision stands whenever it has one, even when the cascading ladder's time is
    /// earlier. Only when the model leaves the invoice to it does the cascading ladder's time take
    /// over, and that leaves the static ladder where it is.
    #[test]
    fn the_fallback_fills_in_only_when_the_model_has_no_time() {
        use ScheduleSource::{Fallback, Model};

        // 2 rungs used throughout, so a kept position leaves the count at 2.
        let static_ladder_progress = StaticLadderProgress { consumed_rungs: 2 };
        let kept_by = |source, hours| {
            FinalDecision::Scheduled(ScheduleDecision::keep_rung(
                &static_ladder_progress,
                at(hours),
                source,
            ))
        };
        let model_scheduled = ModelDecision::Scheduled(ScheduleDecision::keep_rung(
            &static_ladder_progress,
            at(336),
            Model,
        ));

        #[rustfmt::skip]
        let cases = [
            // model decision,                fallback,                         expected
            (model_scheduled,                 FallbackTime::At(at(240)),        kept_by(Model, 336)),
            (ModelDecision::LeftToFallback,   FallbackTime::At(at(240)),        kept_by(Fallback, 240)),
            (ModelDecision::LeftToFallback,   FallbackTime::LadderExhausted,    FinalDecision::NoTimeAnywhere),
        ];

        for (model_decision, fallback_time, expected) in cases {
            let row = format!("model={model_decision:?} fallback={fallback_time:?}");
            let decision = decide_with_cascading_fallback(
                model_decision,
                &static_ladder_progress,
                fallback_time,
            );

            assert_eq!(decision, expected, "{row}");
        }
    }
}
