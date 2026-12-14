pub mod models;
pub mod types;

use api_models::enums::RevenueRecoveryAlgorithmType;
use common_utils::errors::CustomResult;
use hyperswitch_domain_models::{
    payments::PaymentIntent, revenue_recovery::retry_stats_cluster_key::RetryStatsClusterKey,
};
use router_env::logger;
use scheduler::{errors, utils as scheduler_utils};
use storage_impl::revenue_recovery_retry_stats::RevenueRecoveryRetryStatsInterface;

use self::{
    models::day_slot::compute_predicted_retry_time,
    types::{
        ladder::{self, StaticLadderRole},
        model::RetryModelVariant,
        timing::{RetryTiming, RetryTimingParams},
    },
};
use crate::{
    core::revenue_recovery::retry_stats::events::get_cluster_key_for_card,
    db::StorageInterface,
    routes::SessionState,
    types::{
        storage::{
            revenue_recovery as pcr_storage_types,
            revenue_recovery_redis_operation::RedisTokenManager,
        },
        transformers::ForeignFrom,
    },
};

/// When the next retry of an invoice runs, under the retry algorithm.
pub(crate) async fn get_retry_timing(
    state: &SessionState,
    params: RetryTimingParams<'_>,
    dimensions: &crate::core::configs::dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
) -> CustomResult<RetryTiming, errors::ProcessTrackerError> {
    let RetryTimingParams {
        payment_intent,
        retry_algorithm_type,
        retry_count,
        prev_attempt_error_code,
        static_ladder_progress,
        remaining_grace_days,
        remaining_budget,
        provider_merchant_id,
        merchant_context,
    } = params;

    let retry_timing = match retry_algorithm_type {
        RevenueRecoveryAlgorithmType::Monitoring => {
            logger::error!("Monitoring type found for Revenue Recovery retry payment");
            RetryTiming::NoRetries
        }

        RevenueRecoveryAlgorithmType::Cascading => {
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
                    assigned_ab_algorithm: None,
                },
                None => {
                    logger::info!(retry_count, "Retry ladder exhausted for this invoice");
                    RetryTiming::LadderExhausted
                }
            }
        }

        RevenueRecoveryAlgorithmType::Smart => {
            let adaptive_retry_enabled = dimensions
                .get_adaptive_retry_enabled(
                    state.store.as_ref(),
                    state.superposition_service.as_ref(),
                    None,
                )
                .await;

            let ab_dimensions = crate::core::configs::dimension_state::Dimensions::new()
                .with_processor_merchant_id(payment_intent.merchant_id.clone().into())
                .with_provider_merchant_id(provider_merchant_id.clone())
                .with_organization_id(payment_intent.organization_id.clone())
                .with_profile_id(payment_intent.profile_id.clone());

            let ab_enabled = ab_dimensions
                .get_revenue_recovery_ab_enabled(
                    state.store.as_ref(),
                    state.superposition_service.as_ref(),
                    None,
                )
                .await;

            if ab_enabled || adaptive_retry_enabled {
                let connector_customer_id = payment_intent
                    .extract_connector_customer_id_from_payment_intent()
                    .ok();
                let invoice_card = payment_intent
                    .feature_metadata
                    .as_ref()
                    .and_then(|metadata| metadata.payment_revenue_recovery_metadata.as_ref())
                    .map(|metadata| {
                        metadata
                            .billing_connector_payment_details
                            .payment_processor_token
                            .as_str()
                    });
                // Keyed on the invoice's card, as the card the retry is made with is chosen after
                // its time.
                let error_code = match connector_customer_id.as_deref() {
                    Some(connector_customer_id) => {
                        RedisTokenManager::get_last_mit_failure(
                            state,
                            connector_customer_id,
                            invoice_card,
                        )
                        .await
                    }
                    None => None,
                }
                .and_then(|failure| failure.standardised_error_code);
                let cluster_key = get_cluster_key_for_card(
                    state,
                    error_code,
                    payment_intent.get_billing_country(),
                    connector_customer_id.as_deref(),
                    invoice_card,
                )
                .await;
                // Same shape as the cascading arm — compute the schedule time, then gate on the
                // token. The addition is the model's candidate, and the variant says both how it
                // is produced and whether the static ladder bounds it; the cascading ladder covers
                // only what every source in play declines.
                //
                // Enrolled and unenrolled invoices differ ONLY in that variant. The allowances it
                // works against arrive as arguments, and everything after it — the fallback, the
                // decision, the token — is shared, so enrolling an invoice cannot change whether
                // it gets retried at all.
                let (model_time, assigned_algorithm) = if ab_enabled {
                    let (time, algorithm) = get_ab_routed_retry_time(
                        state,
                        payment_intent,
                        &cluster_key,
                        error_code,
                        remaining_grace_days,
                        remaining_budget,
                        merchant_context,
                        &ab_dimensions,
                    )
                    .await;
                    (time, Some(algorithm))
                } else {
                    let time = match error_code {
                        // Not enrolled in A/B routing, so this runs the baseline pairing.
                        Some(error_code) => compute_model_retry_time(
                            state,
                            &cluster_key,
                            error_code,
                            remaining_grace_days,
                            remaining_budget,
                            RetryModelVariant::default(),
                        )
                        .await
                        .map(common_utils::date_time::convert_to_pdt),
                        // Counted here as well as on the A/B branch: the condition is the same,
                        // and with A/B off this is the branch every invoice takes, so counting it
                        // only there would read zero exactly when it matters.
                        None => {
                            crate::routes::metrics::REVENUE_RECOVERY_AB_MISSING_ERROR_CODE.add(
                                1,
                                router_env::metric_attributes!(("algorithm", "unenrolled")),
                            );
                            logger::info!(
                                payment_id = %payment_intent.id.get_string_repr(),
                                "retry model: the invoice's card has no failure with a \
                                 standardised error code, so the model cannot be consulted — \
                                 falling back to the cascading ladder"
                            );
                            None
                        }
                    };
                    (time, None)
                };

                let ladder_role = assigned_algorithm.map_or_else(
                    || RetryModelVariant::default().ladder,
                    |arm| RetryModelVariant::from(arm).ladder,
                );
                let queried_rung = static_ladder_progress.next_rung();

                // Read only where it can win, and only while the merchant's configured length
                // still has the rung being asked for. Rungs run 1..=max.
                let static_time = match ladder_role {
                    StaticLadderRole::Standby => None,
                    StaticLadderRole::Ceiling => {
                        let max_hybrid_cascading_retry_count = {
                            let dimensions =
                                crate::core::configs::dimension_state::Dimensions::new()
                                    .with_processor_merchant_id(
                                        payment_intent.merchant_id.clone().into(),
                                    )
                                    .with_provider_merchant_id(provider_merchant_id)
                                    .with_profile_id(payment_intent.profile_id.clone());
                            dimensions
                                .get_recovery_max_hybrid_cascading_retry_count(
                                    state.store.as_ref(),
                                    state.superposition_service.as_ref(),
                                    None,
                                )
                                .await
                        };

                        if queried_rung <= max_hybrid_cascading_retry_count {
                            get_schedule_time_to_retry_adaptive_payments(
                                state.store.as_ref(),
                                state.superposition_service.as_ref(),
                                dimensions,
                                queried_rung,
                            )
                            .await
                        } else {
                            logger::info!(
                                queried_rung,
                                max_hybrid_cascading_retry_count,
                                "hybrid ladder spent for this invoice — the merchant's configured \
                                 length is reached, so the model's time stands unbounded"
                            );
                            None
                        }
                    }
                };

                // The global fallback for everything the sources above decline, indexed by the
                // invoice's overall retry count. `None` means "not consulted", not "nothing left".
                let fallback_time = match (model_time, static_time) {
                    (None, None) => {
                        get_schedule_time_to_retry_mit_payments(
                            state.store.as_ref(),
                            state.superposition_service.as_ref(),
                            dimensions,
                            retry_count,
                        )
                        .await
                    }
                    _ => None,
                };

                let decision = ladder::decide_next_retry(
                    static_ladder_progress,
                    ladder_role,
                    queried_rung,
                    model_time,
                    static_time,
                    fallback_time,
                )
                .ok_or_else(|| {
                    logger::error!(
                        retry_count = retry_count,
                        queried_rung = queried_rung,
                        ladder_role = ?ladder_role,
                        error_code = ?error_code,
                        invoice_error_code = ?prev_attempt_error_code,
                        remaining_grace_days = remaining_grace_days,
                        remaining_budget = remaining_budget,
                        "No retry time available — every source in play declined and the MIT \
                         cascading ladder had nothing left"
                    );
                    // Counted, not just logged: an arm that loses invoices at a different rate
                    // from another is measuring its own drop rate rather than retry quality, and
                    // an aggregate count cannot show that.
                    crate::routes::metrics::REVENUE_RECOVERY_NO_SCHEDULE_TIME.add(
                        1,
                        router_env::metric_attributes!((
                            "algorithm",
                            assigned_algorithm
                                .map_or_else(|| "unenrolled".to_string(), |arm| arm.to_string())
                        )),
                    );
                    errors::ProcessTrackerError::FlowExecutionError {
                        flow: "revenue_recovery_no_schedule_time",
                    }
                })?;

                logger::info!(
                    source = ?decision.source,
                    retry_count = retry_count,
                    ladder_role = ?ladder_role,
                    queried_rung = queried_rung,
                    model_time = ?model_time,
                    static_time = ?static_time,
                    fallback_time = ?fallback_time,
                    consumed_rungs = decision.next_progress.consumed_rungs,
                    error_code = ?error_code,
                    invoice_error_code = ?prev_attempt_error_code,
                    remaining_grace_days = remaining_grace_days,
                    remaining_budget = remaining_budget,
                    ab_enabled = ab_enabled,
                    schedule_time = ?decision.schedule_time,
                    "Retry decision"
                );

                RetryTiming::At {
                    retry_time: decision.schedule_time,
                    next_static_ladder_progress: Some(decision.next_progress),
                    assigned_ab_algorithm: assigned_algorithm,
                }
            } else {
                RetryTiming::Decider
            }
        }
    };

    Ok(retry_timing)
}

/// Picks the retry time for an invoice enrolled in A/B routing, then finds a token for it.
#[allow(clippy::too_many_arguments)]
async fn get_ab_routed_retry_time(
    state: &SessionState,
    payment_intent: &PaymentIntent,
    cluster_key: &RetryStatsClusterKey,
    error_code: Option<common_enums::StandardisedCode>,
    remaining_grace_days: u32,
    remaining_budget: u32,
    // Both needed only to assign an implementation to an invoice that arrives without one
    merchant_context: pcr_storage_types::RecoveryMerchantContext<'_>,
    ab_dimensions: &crate::core::configs::dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
) -> (
    Option<time::PrimitiveDateTime>,
    common_enums::RevenueRecoveryABAlgorithm,
) {
    let algorithm = payment_intent
        .feature_metadata
        .as_ref()
        .and_then(|feature_metadata| feature_metadata.payment_revenue_recovery_metadata.as_ref())
        .and_then(|revenue_recovery_metadata| {
            revenue_recovery_metadata.revenue_recovery_ab_routing
        });

    logger::info!(
        payment_id = %payment_intent.id.get_string_repr(),
        ?algorithm,
        "A/B routing read the retry implementation assigned to this invoice"
    );

    // Resolve the arm first, then run it once. Dispatching inside the arms would leave the
    // just-assigned invoice on a second path, and an arm added to only one of them would run the
    // wrong algorithm on an invoice's FIRST retry and the right one thereafter.
    let assigned_algorithm = match algorithm {
        Some(assigned_algorithm) => assigned_algorithm,
        None => {
            crate::routes::metrics::REVENUE_RECOVERY_AB_UNASSIGNED_ALGORITHM.add(1, &[]);

            super::assign_and_record_ab_routing(
                state,
                &payment_intent.id,
                payment_intent
                    .feature_metadata
                    .as_ref()
                    .map(api_models::payments::FeatureMetadata::foreign_from),
                merchant_context,
                ab_dimensions,
            )
            .await
        }
    };

    let schedule_time = get_retry_time_for_error_code(
        state,
        assigned_algorithm,
        cluster_key,
        error_code,
        remaining_grace_days,
        remaining_budget,
    )
    .await;

    logger::info!(
        ?assigned_algorithm,
        schedule_time = ?schedule_time,
        "A/B routing ran the invoice's assigned arm"
    );

    (schedule_time, assigned_algorithm)
}

/// The assigned arm's retry time for an invoice, or `None` when the model cannot be consulted.
async fn get_retry_time_for_error_code(
    state: &SessionState,
    algorithm: common_enums::RevenueRecoveryABAlgorithm,
    cluster_key: &RetryStatsClusterKey,
    error_code: Option<common_enums::StandardisedCode>,
    remaining_grace_days: u32,
    remaining_budget: u32,
) -> Option<time::PrimitiveDateTime> {
    let Some(error_code) = error_code else {
        crate::routes::metrics::REVENUE_RECOVERY_AB_MISSING_ERROR_CODE.add(
            1,
            router_env::metric_attributes!(("algorithm", algorithm.to_string())),
        );
        logger::info!(
            ?algorithm,
            "retry model: the invoice's card has no failure with a standardised error code, so \
             the model cannot be consulted — falling back to the cascading ladder"
        );
        return None;
    };

    compute_model_retry_time(
        state,
        cluster_key,
        error_code,
        remaining_grace_days,
        remaining_budget,
        RetryModelVariant::from(algorithm),
    )
    .await
    .map(common_utils::date_time::convert_to_pdt)
}

/// Retry time for a failed invoice: fetch the success stats of the invoice's cluster, or of its
/// (standardised) error code alone when that cluster has none, and ask the assigned retry model
/// when to retry.
///
/// `remaining_grace_days` and `remaining_budget` are resolved by the caller (from the invoice's
/// grace window and retry allowance) and passed straight through to the model.
///
/// Returns `None` on every "no opinion" case — no stats recorded for the cluster yet, a lookup
/// failure (a corrupt stored key/document surfaces as one), or the model itself declining — so the
/// caller always has the global fallback behind it. The returned instant is UTC
/// (`OffsetDateTime`); the codebase stays in explicit UTC and only converts to a naive
/// `PrimitiveDateTime` at the schedule boundary.
pub async fn compute_model_retry_time(
    state: &SessionState,
    cluster_key: &RetryStatsClusterKey,
    error_code: common_enums::StandardisedCode,
    remaining_grace_days: u32,
    remaining_budget: u32,
    variant: RetryModelVariant,
) -> Option<time::OffsetDateTime> {
    // The store builds the cluster key and parses the stored document internally. A missing cluster
    // and a failed lookup both decline, but they are different problems, so they are logged apart —
    // a cluster with no history yet is the ordinary reason this path produces no time.
    let store = state.store.get_revenue_recovery_retry_stats_store();
    let cluster_record = store
        .find_revenue_recovery_retry_stats_by_cluster_key(cluster_key)
        .await
        .unwrap_or_else(|error| {
            logger::error!(
                ?error,
                ?cluster_key,
                "retry model: failed to fetch cluster stats"
            );
            crate::routes::metrics::REVENUE_RECOVERY_STATS_LOOKUP_FAILED.add(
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
    let record = match stats_record {
        Ok(Some(record)) => record,
        Ok(None) => {
            logger::info!(
                ?error_code,
                remaining_grace_days,
                remaining_budget,
                "retry model: no retry outcomes recorded for this cluster yet — declining"
            );
            return None;
        }
        Err(error) => {
            logger::error!(?error, ?error_code, "retry model: failed to fetch stats");
            // Counted apart from the cold-start decline above: that one is expected and shrinks as
            // clusters accumulate history, this one is the store failing and does not.
            crate::routes::metrics::REVENUE_RECOVERY_STATS_LOOKUP_FAILED.add(
                1,
                router_env::metric_attributes!(("cluster", error_code.to_string())),
            );
            return None;
        }
    };

    logger::debug!(
        cluster_key = %record.cluster_key.as_db_string(),
        remaining_grace_days,
        remaining_budget,
        "retry model: stats fetched — running the model"
    );

    // Each tunable validates itself and warns on the way past, so a misconfigured deployment is
    // visible rather than silently degraded. See the `resolve` methods for what each rejects.
    let retry_time = compute_predicted_retry_time(
        &record.stats,
        remaining_budget,
        remaining_grace_days,
        state.conf.revenue_recovery.default_retry_hour_utc.resolve(),
        variant,
        state.conf.revenue_recovery.exploration_floor.resolve(),
        state.conf.revenue_recovery.tie_tolerance.resolve(),
    );

    // Every reason the model itself declines (empty grace window, spent budget, a sampler that
    // fired nothing) is logged at debug inside the model, which is off in production. Log the
    // decline once here at info so the rate is visible; the reason stays at debug.
    if retry_time.is_none() {
        logger::info!(
            ?error_code,
            remaining_grace_days,
            remaining_budget,
            combine = ?variant.combine,
            selection = ?variant.selection,
            "retry model: declined to schedule — falling back to the cascading ladder"
        );
    }

    retry_time
}

pub(crate) async fn get_schedule_time_to_retry_mit_payments(
    db: &dyn StorageInterface,
    superposition_client: &external_services::superposition::SuperpositionClient,
    dimensions: &crate::core::configs::dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    retry_count: u32,
) -> Option<time::PrimitiveDateTime> {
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
    dimensions: &crate::core::configs::dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    queried_rung: u32,
) -> Option<time::PrimitiveDateTime> {
    let mapping = dimensions
        .get_pt_mapping_adaptive_retries(db, superposition_client, None)
        .await;

    let time_delta = scheduler_utils::get_pcr_payments_retry_schedule_time(mapping, queried_rung);

    scheduler_utils::get_time_from_delta(time_delta)
}
