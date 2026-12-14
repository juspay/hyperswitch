#[cfg(feature = "olap")]
use strum::IntoEnumIterator;

use crate::core::payouts::gateway as payout_gateway;
#[cfg(feature = "v1")]
use crate::core::payouts::should_allow_payouts::ShouldAllowPayouts;
pub mod access_token;
pub mod gateway;
#[cfg(feature = "v1")]
pub mod guards;
pub mod helpers;
#[cfg(feature = "v1")]
pub mod proxy;
#[cfg(feature = "payout_retry")]
pub mod retry;
pub mod should_allow_payouts;
pub mod transformers;
pub mod validator;
use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
    vec::IntoIter,
};

use api_models::{self, enums as api_enums, payouts::PayoutLinkResponse};
#[cfg(feature = "olap")]
use api_models::{admin::MerchantConnectorInfo, payments as payment_enums};
#[cfg(feature = "payout_retry")]
use common_enums::PayoutRetryType;
use common_utils::{
    consts,
    ext_traits::{AsyncExt, ValueExt},
    fp_utils,
    id_type::{self, GenerateId},
    link_utils::{GenericLinkStatus, GenericLinkUiConfig, PayoutLinkData, PayoutLinkStatus},
    payout_method_utils, pii,
    types::{MinorUnit, UnifiedCode, UnifiedMessage},
    validation::ValidateXSSOrSQLi,
};
use diesel_models::{
    enums as storage_enums,
    generic_link::{GenericLinkNew, PayoutLink},
    types::FeatureMetadata,
    CommonMandateReference, PayoutsMandateReference, PayoutsMandateReferenceRecord,
};
use error_stack::{report, ResultExt};
use external_services::grpc_client;
#[cfg(feature = "olap")]
use futures::future::join_all;
#[cfg(feature = "v1")]
use helpers::PayoutCustomerLookup;
use hyperswitch_domain_models::{self as domain_models, payment_methods::PaymentMethod};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
#[cfg(feature = "payout_retry")]
use retry::GsmValidation;
use router_env::{instrument, logger, Env};
use scheduler::utils as pt_utils;
use time::Duration;
use validator::PayoutExecutionKindValidation;

#[cfg(all(feature = "olap", feature = "payouts"))]
use crate::consts as payout_consts;
#[cfg(feature = "payout_retry")]
use crate::core::fraud_check::types::PayoutFrmApplicability;
#[cfg(feature = "olap")]
use crate::types::PayoutActionData;
use crate::{
    core::{
        configs::dimension_state,
        errors::{
            self, ConnectorErrorExt, CustomResult, RouterResponse, RouterResult, StorageErrorExt,
        },
        fraud_check::{
            self, get_frm_merchant_connector_account_and_routing_algorithm,
            get_payout_frm_applicability, types::PayoutFrmOutcome,
        },
        payments::{self, customers, helpers as payment_helpers, HeaderPayload},
        payouts::gateway::context as gateway_context,
        unified_connector_service::{self, should_call_unified_connector_service},
        utils as core_utils,
    },
    db::StorageInterface,
    routes::{metrics, SessionState},
    services,
    types::{
        self,
        api::{self, payments as payment_api_types, payouts},
        domain,
        storage::{self, PaymentRoutingInfo},
        transformers::{ForeignFrom, ForeignTryFrom},
    },
    utils::{self, OptionExt},
    workflows::payout_sync,
};

macro_rules! handle_payout_pre_frm_result {
    ($result:expr, $failure_mode:expr, $platform:expr, $fail_open_value:expr) => {{
        match $result {
            Ok(value) => Ok(value),
            Err(error) => match $failure_mode {
                common_enums::PreFrmFailureMode::FailOpen => {
                    logger::info!(
                        "Payout pre FRM actions failed, continuing due to FailOpen mode. Error: {:?}",
                        error
                    );
                    metrics::FRM_FAILURE.add(
                        1,
                        router_env::metric_attributes!(
                            (
                                "merchant_id",
                                $platform.get_processor().get_account().get_id().clone()
                            ),
                            ("error_type", error.current_context().to_string())
                        ),
                    );
                    Ok($fail_open_value)
                }
                common_enums::PreFrmFailureMode::FailClosed => {
                    logger::info!(
                        "Payout pre FRM actions failed, propagating error due to FailClosed mode"
                    );
                    Err(error)
                }
            },
        }
    }};
}

#[cfg(feature = "payout_retry")]
pub(super) use handle_payout_pre_frm_result;

// ********************************************** TYPES **********************************************
/// Distinguishes standard payout actions from manual review decisions.
#[derive(Clone, Copy, Debug)]
pub enum PayoutActionType {
    Standard,
    Review,
}

/// Identifies the operation so the loader can validate its persisted payout state.
pub(crate) enum PayoutRequest {
    Create(Box<payouts::PayoutCreateRequest>),
    Retrieve(payouts::PayoutRetrieveRequest),
    Fulfill(payouts::PayoutActionRequest, PayoutActionType),
    Cancel(payouts::PayoutActionRequest, PayoutActionType),
    Webhook(payouts::PayoutActionRequest),
}

#[derive(Clone)]
pub struct PayoutData {
    pub billing_address: Option<domain_models::address::Address>,
    pub business_profile: domain::Profile,
    pub customer_details: Option<domain::Customer>,
    pub merchant_connector_account: Option<payment_helpers::MerchantConnectorAccountType>,
    pub payouts: storage::Payouts,
    pub payout_attempt: storage::PayoutAttempt,
    pub payout_method_data: Option<payouts::PayoutMethodData>,
    /// Request-only vault tokens; never treat them as raw payout data.
    #[cfg(feature = "v1")]
    pub external_vault_pmd: Option<domain_models::payouts::proxy::ExternalVaultPayoutMethodData>,
    #[cfg(feature = "v1")]
    pub execution_context: proxy::PayoutExecutionContext,
    pub profile_id: id_type::ProfileId,
    pub should_terminate: bool,
    pub payout_link: Option<PayoutLink>,
    pub current_locale: String,
    pub payment_method: Option<PaymentMethod>,
    pub connector_transfer_method_id: Option<String>,
    pub browser_info: Option<domain_models::router_request_types::BrowserInformation>,
    pub source_bank_data: Option<api_models::payouts::BankTransfer>,
    pub attempts: Option<Vec<storage::PayoutAttempt>>,
    pub fraud_check: Option<storage::FraudCheck>,
    /// Payout guard counter keys, set when the guard allows the payout
    #[cfg(feature = "v1")]
    pub guard_data: Option<domain_models::card_testing_guard_data::PayoutGuardData>,
}

impl PayoutData {
    pub fn validate_customer(&self) -> RouterResult<()> {
        let customer =
            self.customer_details
                .as_ref()
                .ok_or_else(|| match self.payouts.customer_id {
                    None => report!(errors::ApiErrorResponse::MissingRequiredField {
                        field_name: "customer_id".into(),
                    }),
                    Some(_) => report!(errors::ApiErrorResponse::CustomerNotFound),
                })?;

        fp_utils::when(
            customer
                .name
                .as_ref()
                .is_some_and(|name| name.peek() == pii::REDACTED),
            || Err(report!(errors::ApiErrorResponse::CustomerRedacted)),
        )
    }

    /// Clears an earlier attempt's counter keys so a blocked payout isn't counted
    #[cfg(feature = "v1")]
    fn reset_guard_data(&mut self) {
        self.guard_data = None;
    }

    /// Runs the card testing guard on card payouts, allowing all others
    #[cfg(feature = "v1")]
    async fn run_card_testing_guard(
        &mut self,
        state: &SessionState,
        platform: &domain::Platform,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    ) -> RouterResult<guards::PayoutGuardOutcome> {
        // The payout type stays unset when the card only arrives in a later update
        let is_card_payout = self.payouts.payout_type == Some(common_enums::PayoutType::Card)
            || matches!(
                self.payout_method_data,
                Some(payouts::PayoutMethodData::Card(_))
            );

        match is_card_payout {
            true => {
                let card_testing_guard =
                    guards::card_testing::CardTestingGuard::new(state, platform, dimensions).await;
                guards::run_guard(card_testing_guard, state, platform, self, dimensions).await
            }
            false => Ok(guards::PayoutGuardOutcome::Allow),
        }
    }

    /// Runs the card testing guard before a manual fulfill, marking the payout failed if it blocks
    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn is_payout_fulfillment_blocked(
        &mut self,
        state: &SessionState,
        platform: &domain::Platform,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<bool> {
        self.reset_guard_data();

        let profile_dimensions = dimensions.with_profile_id(self.business_profile.get_id().clone());

        let guard_outcome = self
            .run_card_testing_guard(state, platform, &profile_dimensions)
            .await?;

        self.apply_guard_outcome(state, platform, guard_outcome)
            .await
    }

    /// Marks the payout failed if a guard blocked it, returning whether one did
    #[cfg(feature = "v1")]
    async fn apply_guard_outcome(
        &mut self,
        state: &SessionState,
        platform: &domain::Platform,
        guard_outcome: guards::PayoutGuardOutcome,
    ) -> RouterResult<bool> {
        match guard_outcome {
            guards::PayoutGuardOutcome::Block(block_details) => {
                guards::update_blocked_payout_tracker(state, platform, self, block_details).await?;
                Ok(true)
            }
            guards::PayoutGuardOutcome::Allow => Ok(false),
        }
    }

    /// Increments the card testing guard counters if the payout failed or is ineligible
    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn record_card_testing_failure(&self, state: &SessionState) {
        let guard_data = self
            .guard_data
            .as_ref()
            .filter(|_| self.payout_attempt.status.is_card_testing_failure());

        if let Some(guard_data) = guard_data {
            let cache_keys = [
                guard_data.card_blocking_cache_key.as_deref(),
                guard_data.customer_id_blocking_cache_key.as_deref(),
            ];

            for cache_key in cache_keys.into_iter().flatten() {
                if let Err(error) = guards::card_testing::CardTestingGuard::increment_blocked_count(
                    state,
                    cache_key,
                    guard_data.guard_expiry.into(),
                )
                .await
                {
                    logger::error!(
                        ?error,
                        "Failed to increment a payout card testing guard counter"
                    );
                }
            }
        }
    }
}

// ********************************************** CORE FLOWS **********************************************
pub fn get_next_connector(
    connectors: &mut IntoIter<api::ConnectorRoutingData>,
) -> RouterResult<api::ConnectorRoutingData> {
    connectors
        .next()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Connector not found in connectors iterator")
}

#[cfg(all(feature = "payouts", feature = "v1"))]
pub async fn get_connector_choice(
    state: &SessionState,
    processor: &domain::Processor,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    connector: Option<String>,
    routing_algorithm: Option<serde_json::Value>,
    payout_data: &mut PayoutData,
    eligible_connectors: Option<Vec<api_enums::PayoutConnectors>>,
) -> RouterResult<api::ConnectorCallType> {
    let eligible_routable_connectors = eligible_connectors.map(|connectors| {
        connectors
            .into_iter()
            .map(api::enums::RoutableConnectors::from)
            .collect()
    });
    let connector_choice = helpers::get_default_payout_connector(state, routing_algorithm).await?;
    match connector_choice {
        api::ConnectorChoice::SessionMultiple(_) => {
            Err(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Invalid connector choice - SessionMultiple")?
        }

        api::ConnectorChoice::StraightThrough(straight_through) => {
            let request_straight_through: api::routing::StraightThroughAlgorithm = straight_through
                .clone()
                .parse_value("StraightThroughAlgorithm")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Invalid straight through routing rules format")?;
            payout_data.payout_attempt.routing_info = Some(straight_through);
            let mut routing_data = storage::RoutingData {
                routed_through: connector,
                merchant_connector_id: None,
                algorithm: Some(request_straight_through.clone()),
                routing_info: PaymentRoutingInfo {
                    algorithm: None,
                    pre_routing_results: None,
                },
            };
            let decided_connector = helpers::decide_payout_connector(
                state,
                processor,
                dimensions,
                Some(request_straight_through),
                &mut routing_data,
                payout_data,
                eligible_routable_connectors,
            )
            .await?;

            payout_data.payout_attempt.connector = routing_data.routed_through.clone();
            payout_data.payout_attempt.merchant_connector_id =
                routing_data.merchant_connector_id.clone();

            Ok(decided_connector)
        }

        api::ConnectorChoice::Decide => {
            let mut routing_data = storage::RoutingData {
                routed_through: connector,
                merchant_connector_id: None,
                algorithm: None,
                routing_info: PaymentRoutingInfo {
                    algorithm: None,
                    pre_routing_results: None,
                },
            };
            let decided_connector = helpers::decide_payout_connector(
                state,
                processor,
                dimensions,
                None,
                &mut routing_data,
                payout_data,
                eligible_routable_connectors,
            )
            .await?;

            payout_data.payout_attempt.connector = routing_data.routed_through.clone();
            payout_data.payout_attempt.merchant_connector_id =
                routing_data.merchant_connector_id.clone();

            Ok(decided_connector)
        }
    }
}

#[instrument(skip_all)]
pub async fn make_connector_decision(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_call_type: api::ConnectorCallType,
    payout_data: &mut PayoutData,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<()> {
    let profile_dimensions =
        dimensions.with_profile_id(payout_data.business_profile.get_id().clone());

    let pre_frm_failure_mode = profile_dimensions
        .get_pre_frm_failure_mode(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;

    let payout_frm_call = profile_dimensions
        .get_payout_frm_call(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;

    let frm_merchant_connector_account_and_routing_algorithm = if payout_frm_call {
        handle_payout_pre_frm_result!(
            get_frm_merchant_connector_account_and_routing_algorithm(state, platform, payout_data)
                .await,
            &pre_frm_failure_mode,
            platform,
            None
        )?
    } else {
        None
    };

    let payout_frm_applicability = match frm_merchant_connector_account_and_routing_algorithm {
        Some((mca, fra)) => handle_payout_pre_frm_result!(
            get_payout_frm_applicability(payout_data, mca, fra).await,
            &pre_frm_failure_mode,
            platform,
            None
        )?,
        None => None,
    };

    match connector_call_type {
        api::ConnectorCallType::PreDetermined(routing_data) => {
            let frm_outcome = match payout_frm_applicability.as_ref() {
                Some(applicability) => handle_payout_pre_frm_result!(
                    Box::pin(fraud_check::pre_payouts_frm_core(
                        state,
                        platform,
                        payout_data,
                        &routing_data.connector_data,
                        applicability.clone(),
                        &pre_frm_failure_mode,
                    ))
                    .await,
                    &pre_frm_failure_mode,
                    platform,
                    PayoutFrmOutcome::Continue
                )?,
                None => PayoutFrmOutcome::Continue,
            };

            match frm_outcome {
                PayoutFrmOutcome::Continue => {
                    Box::pin(call_connector_payout(
                        state,
                        platform,
                        header_payload.clone(),
                        &routing_data.connector_data,
                        payout_data,
                        dimensions,
                    ))
                    .await?;

                    #[cfg(feature = "payout_retry")]
                    predetermined_call_connector_type_payout_retry(
                        state,
                        routing_data.connector_data,
                        payout_data,
                        platform,
                        dimensions,
                        header_payload,
                        &pre_frm_failure_mode,
                        payout_frm_applicability.as_ref(),
                    )
                    .await?;
                }
                PayoutFrmOutcome::Blocked => {
                    update_frm_blocked_payout_tracker(state, platform, payout_data).await?;
                }
            }

            Ok(())
        }
        api::ConnectorCallType::Retryable(routing_data) => {
            let mut routing_data = routing_data.into_iter();

            let connector_data = get_next_connector(&mut routing_data)?.connector_data;

            let frm_outcome = match payout_frm_applicability.as_ref() {
                Some(applicability) => handle_payout_pre_frm_result!(
                    Box::pin(fraud_check::pre_payouts_frm_core(
                        state,
                        platform,
                        payout_data,
                        &connector_data,
                        applicability.clone(),
                        &pre_frm_failure_mode,
                    ))
                    .await,
                    &pre_frm_failure_mode,
                    platform,
                    PayoutFrmOutcome::Continue
                )?,
                None => PayoutFrmOutcome::Continue,
            };

            match frm_outcome {
                PayoutFrmOutcome::Continue => {
                    Box::pin(call_connector_payout(
                        state,
                        platform,
                        header_payload.clone(),
                        &connector_data,
                        payout_data,
                        dimensions,
                    ))
                    .await?;

                    #[cfg(feature = "payout_retry")]
                    retryable_call_connector_type_payout_retry(
                        state,
                        routing_data,
                        connector_data,
                        payout_data,
                        platform,
                        dimensions,
                        header_payload,
                        &pre_frm_failure_mode,
                        payout_frm_applicability.as_ref(),
                    )
                    .await?;
                }
                PayoutFrmOutcome::Blocked => {
                    update_frm_blocked_payout_tracker(state, platform, payout_data).await?;
                }
            }

            Ok(())
        }
        _ => Err(errors::ApiErrorResponse::InternalServerError).attach_printable({
            "only PreDetermined and Retryable ConnectorCallTypes are supported".to_string()
        })?,
    }
}

#[cfg(feature = "payout_retry")]
#[allow(clippy::too_many_arguments)]
async fn predetermined_call_connector_type_payout_retry(
    state: &SessionState,
    connector_data: api::ConnectorData,
    payout_data: &mut PayoutData,
    platform: &domain::Platform,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    header_payload: HeaderPayload,
    pre_frm_failure_mode: &common_enums::PreFrmFailureMode,
    payout_frm_applicability: Option<&PayoutFrmApplicability>,
) -> RouterResult<()> {
    let config_bool = retry::config_should_call_gsm_payout(
        state,
        dimensions,
        PayoutRetryType::SingleConnector,
        payout_data.payouts.customer_id.as_ref(),
    )
    .await;

    if config_bool && payout_data.should_call_gsm() {
        Box::pin(retry::do_gsm_single_connector_actions(
            state,
            connector_data,
            payout_data,
            platform,
            dimensions,
            header_payload,
            pre_frm_failure_mode,
            payout_frm_applicability,
        ))
        .await?;
    }

    Ok(())
}

#[cfg(feature = "payout_retry")]
#[allow(clippy::too_many_arguments)]
async fn retryable_call_connector_type_payout_retry(
    state: &SessionState,
    routing_data: IntoIter<api::ConnectorRoutingData>,
    connector_data: api::ConnectorData,
    payout_data: &mut PayoutData,
    platform: &domain::Platform,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    header_payload: HeaderPayload,
    pre_frm_failure_mode: &common_enums::PreFrmFailureMode,
    payout_frm_applicability: Option<&PayoutFrmApplicability>,
) -> RouterResult<()> {
    let config_multiple_connector_bool = retry::config_should_call_gsm_payout(
        state,
        dimensions,
        PayoutRetryType::MultiConnector,
        payout_data.payouts.customer_id.as_ref(),
    )
    .await;

    let mut frm_outcome = PayoutFrmOutcome::Continue;

    if config_multiple_connector_bool && payout_data.should_call_gsm() {
        frm_outcome = Box::pin(retry::do_gsm_multiple_connector_actions(
            state,
            routing_data,
            connector_data.clone(),
            payout_data,
            platform,
            dimensions,
            header_payload.clone(),
            pre_frm_failure_mode,
            payout_frm_applicability,
        ))
        .await?;
    }

    if frm_outcome == PayoutFrmOutcome::Continue {
        let config_single_connector_bool = retry::config_should_call_gsm_payout(
            state,
            dimensions,
            PayoutRetryType::SingleConnector,
            payout_data.payouts.customer_id.as_ref(),
        )
        .await;

        if config_single_connector_bool && payout_data.should_call_gsm() {
            Box::pin(retry::do_gsm_single_connector_actions(
                state,
                connector_data,
                payout_data,
                platform,
                dimensions,
                header_payload,
                pre_frm_failure_mode,
                payout_frm_applicability,
            ))
            .await?;
        }
    }

    Ok(())
}

#[instrument(skip_all)]
async fn update_frm_blocked_payout_tracker(
    state: &SessionState,
    platform: &domain::Platform,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    let fraud_check = payout_data
        .fraud_check
        .as_ref()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Missing fraud_check on FRM blocked payout")?;

    let db = &*state.store;
    let storage_scheme = platform.get_processor().get_account().storage_scheme;

    let active_frm_id = fraud_check.frm_id.clone();
    let error_code = fraud_check.frm_status.to_string();
    let error_message = fraud_check
        .frm_reason
        .as_ref()
        .map(|reason| match reason {
            serde_json::Value::String(value) => value.clone(),
            other => other.to_string(),
        })
        .or(fraud_check.frm_error.clone());

    payout_data.payout_attempt = db
        .update_payout_attempt(
            &payout_data.payout_attempt,
            storage::PayoutAttemptUpdate::StatusUpdate {
                status: common_enums::PayoutStatus::Failed,
                error_code: Some(error_code),
                error_message,
                active_frm_id: Some(active_frm_id),
                is_eligible: Some(false),
                unified_code: None,
                unified_message: None,
                connector_eligibility_reference_id: None,
                connector_payout_id: None,
                payout_connector_metadata: None,
            },
            &payout_data.payouts,
            storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error updating payout attempt after FRM rejection")?;

    payout_data.payouts = db
        .update_payout(
            &payout_data.payouts,
            storage::PayoutsUpdate::StatusUpdate {
                status: common_enums::PayoutStatus::Failed,
            },
            &payout_data.payout_attempt,
            platform.get_processor().get_key_store(),
            storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error updating payout after FRM rejection")?;

    Ok(())
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn payouts_core(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    payout_data: &mut PayoutData,
    routing_algorithm: Option<serde_json::Value>,
    eligible_connectors: Option<Vec<api_enums::PayoutConnectors>>,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<()> {
    payout_data
        .payout_attempt
        .execution_kind
        .validate_normal_execution_kind()?;
    let payout_attempt = &payout_data.payout_attempt;

    // Form connector data
    let connector_call_type = get_connector_choice(
        state,
        platform.get_processor(),
        &dimensions.with_profile_id(payout_data.business_profile.get_id().clone()),
        payout_attempt.connector.clone(),
        routing_algorithm,
        payout_data,
        eligible_connectors,
    )
    .await?;

    // Call connector steps
    let connector_decision_result = Box::pin(make_connector_decision(
        state,
        platform,
        header_payload,
        connector_call_type,
        payout_data,
        dimensions,
    ))
    .await;

    // Counted once per submission, after retries, even if the connector flow erred
    payout_data.record_card_testing_failure(state).await;

    connector_decision_result
}

#[cfg(feature = "v2")]
#[instrument(skip_all)]
pub async fn payouts_core(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    payout_data: &mut PayoutData,
    routing_algorithm: Option<serde_json::Value>,
    eligible_connectors: Option<Vec<api_enums::PayoutConnectors>>,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<()> {
    todo!()
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn payouts_create_core_wrapper(
    state: SessionState,
    platform: domain::Platform,
    auth_profile: Option<domain::Profile>,
    header_payload: HeaderPayload,
    req: payouts::PayoutCreateRequest,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    let mut req = req;
    let profile = match auth_profile {
        Some(profile) => {
            validator::validate_payout_condition(
                profile.merchant_id != *platform.get_processor().get_account().get_id()
                    || req
                        .profile_id
                        .as_ref()
                        .is_some_and(|id| id != profile.get_id()),
                "Payout profile does not match the authenticated merchant and profile",
            )?;
            req.profile_id = Some(profile.get_id().clone());
            profile
        }
        // V1 API-key authentication has no profile when X-Profile-Id is omitted.
        None => {
            core_utils::get_profile_from_business_details(
                req.business_country,
                req.business_label.as_ref(),
                platform.get_processor(),
                req.profile_id.as_ref(),
                state.accounts_store.as_ref(),
            )
            .await?
        }
    };
    let provider_profile =
        payment_helpers::resolve_provider_profile(&state, &platform, &profile).await?;
    match provider_profile
        .external_vault_details
        .is_external_vault_enabled()
    {
        true => {
            Box::pin(
                proxy::ExternalVaultPayout {
                    state: &state,
                    platform: &platform,
                }
                .payouts_proxy_core(header_payload, req, profile, provider_profile),
            )
            .await
        }
        false => Box::pin(payouts_create_core(state, platform, header_payload, req)).await,
    }
}

#[instrument(skip_all)]
pub async fn payouts_create_core(
    state: SessionState,
    platform: domain::Platform,
    header_payload: HeaderPayload,
    req: payouts::PayoutCreateRequest,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
    // Validate create request
    let (payout_id, payout_method_data, business_profile, customer, payment_method) = Box::pin(
        validator::validate_create_request(&state, &platform, &req, &dimensions),
    )
    .await?;

    let dimensions = dimensions.with_profile_id(business_profile.get_id().clone());
    // Create DB entries
    let mut payout_data = Box::pin(payout_create_db_entries(
        &state,
        &platform,
        &req,
        &payout_id,
        business_profile,
        payout_method_data.as_ref(),
        &state.locale,
        customer.as_ref(),
        payment_method.clone(),
        &dimensions,
        api_enums::PayoutExecutionKind::Normal,
    ))
    .await?;

    let payout_attempt = payout_data.payout_attempt.to_owned();
    let payout_type = payout_data.payouts.payout_type.to_owned();

    // Persist payout method data in temp locker
    if req.payout_method_data.is_some() {
        let customer_id = payout_data
            .payouts
            .customer_id
            .clone()
            .get_required_value("customer_id when payout_method_data is provided")?;
        payout_data.payout_method_data = Box::pin(helpers::make_payout_method_data(
            &state,
            req.payout_method_data.as_ref(),
            payout_attempt.payout_token.as_deref(),
            &customer_id,
            &payout_attempt.merchant_id,
            payout_type,
            platform.get_processor().get_key_store(),
            Some(&mut payout_data),
            platform.get_processor().get_account().storage_scheme,
        ))
        .await?;
    }

    if let Some(true) = payout_data.payouts.confirm {
        payouts_core(
            &state,
            &platform,
            header_payload,
            &mut payout_data,
            req.routing.clone(),
            req.connector.clone(),
            &dimensions.without_profile_id(),
        )
        .await?
    };

    trigger_webhook_and_handle_response(&state, &platform, &payout_data).await
}

#[instrument(skip_all)]
pub async fn payouts_confirm_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    req: payouts::PayoutCreateRequest,
    header_payload: HeaderPayload,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    validator::validate_payout_mutation_request(&req)?;

    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let mut payout_data = Box::pin(make_payout_data(
        &state,
        &platform,
        profile_id,
        &PayoutRequest::Create(Box::new(req.to_owned())),
        &state.locale,
        true,
    ))
    .await?;
    let payout_attempt = payout_data.payout_attempt.to_owned();
    let status = payout_attempt.status;

    helpers::validate_payout_status_against_not_allowed_statuses(
        status,
        &[
            storage_enums::PayoutStatus::Cancelled,
            storage_enums::PayoutStatus::Success,
            storage_enums::PayoutStatus::Failed,
            storage_enums::PayoutStatus::Pending,
            storage_enums::PayoutStatus::Ineligible,
            storage_enums::PayoutStatus::NotPermitted,
            storage_enums::PayoutStatus::RequiresFulfillment,
            storage_enums::PayoutStatus::RequiresReview,
            storage_enums::PayoutStatus::RequiresVendorAccountCreation,
        ],
        "confirm",
    )?;

    helpers::update_payouts_and_payout_attempt(&mut payout_data, &platform, &req, &state).await?;

    let db = &*state.store;

    payout_data.payout_link = payout_data
        .payout_link
        .clone()
        .async_map(|pl| async move {
            let payout_link_update = storage::PayoutLinkUpdate::StatusUpdate {
                link_status: PayoutLinkStatus::Submitted,
            };
            db.update_payout_link(pl, payout_link_update)
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout links in db")
        })
        .await
        .transpose()?;

    payouts_core(
        &state,
        &platform,
        header_payload,
        &mut payout_data,
        req.routing.clone(),
        req.connector.clone(),
        &dimensions,
    )
    .await?;

    trigger_webhook_and_handle_response(&state, &platform, &payout_data).await
}

pub async fn payouts_update_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    req: payouts::PayoutCreateRequest,
    header_payload: HeaderPayload,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    validator::validate_payout_mutation_request(&req)?;

    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let payout_id = req.payout_id.clone().get_required_value("payout_id")?;
    let mut payout_data = Box::pin(make_payout_data(
        &state,
        &platform,
        profile_id,
        &PayoutRequest::Create(Box::new(req.to_owned())),
        &state.locale,
        true,
    ))
    .await?;

    let payout_attempt = payout_data.payout_attempt.to_owned();
    let status = payout_attempt.status;

    // Verify update feasibility
    if helpers::is_payout_terminal_state(status) || helpers::is_payout_initiated(status) {
        return Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: format!(
                "Payout {} cannot be updated for status {status}",
                payout_id.get_string_repr()
            ),
        }));
    }
    helpers::update_payouts_and_payout_attempt(&mut payout_data, &platform, &req, &state).await?;
    let payout_attempt = payout_data.payout_attempt.to_owned();

    if (req.connector.is_none(), payout_attempt.connector.is_some()) != (true, true) {
        // if the connector is not updated but was provided during payout create
        payout_data.payout_attempt.connector = None;
        payout_data.payout_attempt.routing_info = None;
    };

    // Update payout method data in temp locker
    if req.payout_method_data.is_some() {
        let customer_id = payout_data
            .payouts
            .customer_id
            .clone()
            .get_required_value("customer_id when payout_method_data is provided")?;
        payout_data.payout_method_data = Box::pin(helpers::make_payout_method_data(
            &state,
            req.payout_method_data.as_ref(),
            payout_attempt.payout_token.as_deref(),
            &customer_id,
            &payout_attempt.merchant_id,
            payout_data.payouts.payout_type,
            platform.get_processor().get_key_store(),
            Some(&mut payout_data),
            platform.get_processor().get_account().storage_scheme,
        ))
        .await?;
    }

    if let Some(true) = payout_data.payouts.confirm {
        payouts_core(
            &state,
            &platform,
            header_payload,
            &mut payout_data,
            req.routing.clone(),
            req.connector.clone(),
            &dimensions,
        )
        .await?;
    }

    trigger_webhook_and_handle_response(&state, &platform, &payout_data).await
}

#[cfg(all(feature = "payouts", feature = "v1"))]
#[instrument(skip_all)]
pub async fn payouts_retrieve_core(
    state: SessionState,
    platform: domain::Platform,
    header_payload: HeaderPayload,
    profile_id: Option<id_type::ProfileId>,
    req: payouts::PayoutRetrieveRequest,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    let mut payout_data = Box::pin(make_payout_data(
        &state,
        &platform,
        profile_id,
        &PayoutRequest::Retrieve(req.to_owned()),
        &state.locale,
        false,
    ))
    .await?;
    let dimensions = dimension_state::Dimensions::new()
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_profile_id(payout_data.business_profile.get_id().clone());
    let payout_attempt = payout_data.payout_attempt.to_owned();
    let status = payout_attempt.status;

    if matches!(req.force_sync, Some(true)) && helpers::should_call_retrieve(status) {
        // Form connector data
        let connector_call_type = get_connector_choice(
            &state,
            platform.get_processor(),
            &dimensions,
            payout_attempt.connector.clone(),
            None,
            &mut payout_data,
            None,
        )
        .await?;

        Box::pin(complete_payout_retrieve(
            &state,
            &platform,
            header_payload,
            connector_call_type,
            &mut payout_data,
        ))
        .await?;
    }

    Ok(services::ApplicationResponse::Json(
        response_handler(&state, &platform, &payout_data).await?,
    ))
}

#[instrument(skip_all)]
pub async fn payouts_cancel_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    header_payload: HeaderPayload,
    req: payouts::PayoutActionRequest,
    action_type: PayoutActionType,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    let mut payout_data = Box::pin(make_payout_data(
        &state,
        &platform,
        profile_id,
        &PayoutRequest::Cancel(req, action_type),
        &state.locale,
        true,
    ))
    .await?;

    let payout_attempt = payout_data.payout_attempt.to_owned();
    let status = payout_attempt.status;

    // Revalidate because hydration can refresh the attempt after a concurrent status update.
    action_type.validate_cancellation_status(&payout_attempt.payout_id, status)?;

    let connector_name = payout_attempt
        .connector
        .as_deref()
        .and_then(|connector| common_enums::connector_enums::Connector::from_str(connector).ok());

    // Make local cancellation
    if helpers::is_eligible_for_local_payout_cancellation(status)
        && connector_name
            .as_ref()
            .map(|name| name.supports_instant_payout(payout_data.payouts.payout_type))
            .unwrap_or(true)
    {
        let status = storage_enums::PayoutStatus::Cancelled;
        let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
            connector_eligibility_reference_id: None,
            connector_payout_id: payout_attempt.connector_payout_id.to_owned(),
            status,
            error_message: Some("Cancelled by user".to_string()),
            error_code: None,
            is_eligible: None,
            unified_code: None,
            unified_message: None,
            payout_connector_metadata: None,
            active_frm_id: None,
        };
        payout_data.payout_attempt = state
            .store
            .update_payout_attempt(
                &payout_attempt,
                updated_payout_attempt,
                &payout_data.payouts,
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error updating payout_attempt in db")?;
        payout_data.payouts = state
            .store
            .update_payout(
                &payout_data.payouts,
                storage::PayoutsUpdate::StatusUpdate { status },
                &payout_data.payout_attempt,
                platform.get_processor().get_key_store(),
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error updating payouts in db")?;

    // Trigger connector's cancellation
    } else {
        // Form connector data
        let connector_data = match &payout_attempt.connector {
            Some(connector) => api::ConnectorData::get_payout_connector_by_name(
                &state.conf.connectors,
                connector,
                api::GetToken::Connector,
                payout_attempt.merchant_connector_id.clone(),
            )
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get the connector data")?,
            _ => Err(errors::ApplicationError::InvalidConfigurationValueError(
                "Connector not found in payout_attempt - should not reach here".to_string(),
            ))
            .change_context(errors::ApiErrorResponse::MissingRequiredField {
                field_name: "connector".into(),
            })
            .attach_printable("Connector not found for payout cancellation")?,
        };

        Box::pin(cancel_payout(
            &state,
            &platform,
            header_payload,
            &connector_data,
            &mut payout_data,
        ))
        .await
        .attach_printable("Payout cancellation failed for given Payout request")?;
    }

    trigger_webhook_and_handle_response(&state, &platform, &payout_data).await
}

#[instrument(skip_all)]
pub async fn payouts_fulfill_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    header_payload: HeaderPayload,
    req: payouts::PayoutActionRequest,
    action_type: PayoutActionType,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    let mut payout_data = Box::pin(make_payout_data(
        &state,
        &platform,
        profile_id,
        &PayoutRequest::Fulfill(req, action_type),
        &state.locale,
        true,
    ))
    .await?;

    let payout_attempt = payout_data.payout_attempt.to_owned();

    // Revalidate because hydration can refresh the attempt after a concurrent status update.
    action_type.validate_fulfillment_status(&payout_attempt.payout_id, payout_attempt.status)?;

    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    // Form connector data
    let connector_data = match &payout_attempt.connector {
        Some(connector) => api::ConnectorData::get_payout_connector_by_name(
            &state.conf.connectors,
            connector,
            api::GetToken::Connector,
            payout_attempt.merchant_connector_id.clone(),
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get the connector data")?,
        _ => Err(errors::ApplicationError::InvalidConfigurationValueError(
            "Connector not found in payout_attempt - should not reach here.".to_string(),
        ))
        .change_context(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "connector".into(),
        })
        .attach_printable("Connector not found for payout fulfillment")?,
    };

    Box::pin(helpers::fetch_payout_method_data(
        &state,
        &mut payout_data,
        &connector_data,
        &platform,
    ))
    .await?;

    // Fetch source_bank_data if not present
    if payout_data.source_bank_data.is_none() {
        payout_data.source_bank_data = helpers::SourceBankDataOperation::get_temp_source_bank_data(
            &state,
            payout_data.payout_attempt.source_bank_data_token.clone(),
            payout_data.customer_details.as_ref().map(|customer| {
                #[cfg(feature = "v1")]
                {
                    customer.get_id().clone()
                }
                #[cfg(not(feature = "v1"))]
                {
                    customer.id.clone()
                }
            }),
            platform.get_processor().get_key_store(),
        )
        .await?;
    }

    #[cfg(feature = "v1")]
    let is_blocked = payout_data
        .is_payout_fulfillment_blocked(&state, &platform, &dimensions)
        .await?;
    #[cfg(not(feature = "v1"))]
    let is_blocked = false;

    if !is_blocked {
        let fulfillment_result = Box::pin(fulfill_payout(
            &state,
            &platform,
            header_payload,
            &connector_data,
            &mut payout_data,
            &dimensions,
        ))
        .await;

        // Counted even if the connector flow erred, as in `payouts_core`
        #[cfg(feature = "v1")]
        payout_data.record_card_testing_failure(&state).await;

        fulfillment_result
            .attach_printable("Payout fulfillment failed for given Payout request")?;
    }

    trigger_webhook_and_handle_response(&state, &platform, &payout_data).await
}

#[cfg(all(feature = "olap", feature = "v2"))]
pub async fn payouts_list_core(
    _state: SessionState,
    _platform: domain::Platform,
    _profile_id_list: Option<Vec<id_type::ProfileId>>,
    _constraints: payouts::PayoutListConstraints,
) -> RouterResponse<payouts::PayoutListResponse> {
    todo!()
}

#[cfg(all(feature = "olap", feature = "v1"))]
pub async fn payouts_list_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
    constraints: payouts::PayoutListConstraints,
) -> RouterResponse<payouts::PayoutListResponse> {
    let merchant_id = platform.get_processor().get_account().get_id();
    let db = state.store.as_ref();
    let payouts = helpers::filter_by_constraints(
        db,
        &constraints,
        merchant_id,
        platform.get_processor().get_key_store(),
        platform.get_processor().get_account().storage_scheme,
    )
    .await
    .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;
    let payouts =
        core_utils::filter_objects_based_on_profile_id_list(profile_id_list.clone(), payouts);

    let mut pi_pa_tuple_vec = PayoutActionData::new();

    for payout in payouts {
        match db
            .find_payout_attempt_by_merchant_id_payout_id_payout_attempt_id(
                merchant_id,
                &payout.payout_id,
                &utils::get_payout_attempt_id(
                    payout.payout_id.get_string_repr(),
                    payout.attempt_count,
                ),
                storage_enums::MerchantStorageScheme::PostgresOnly,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
        {
            Ok(payout_attempt) => {
                let domain_customer = match payout.customer_id.clone() {
                    #[cfg(feature = "v1")]
                    Some(customer_id) => db
                        .find_customer_by_customer_id_merchant_id(
                            &customer_id,
                            merchant_id,
                            platform.get_processor().get_key_store(),
                            platform.get_processor().get_account().storage_scheme,
                            false,
                        )
                        .await
                        .map_err(|err| {
                            let err_msg = format!(
                                "failed while fetching customer for customer_id - {customer_id:?}",
                            );
                            logger::warn!(?err, err_msg);
                        })
                        .ok(),
                    _ => None,
                };

                let payout_id_as_payment_id_type =
                    id_type::PaymentId::wrap(payout.payout_id.get_string_repr().to_string())
                        .change_context(errors::ApiErrorResponse::InvalidRequestData {
                            message: "payout_id contains invalid data".to_string(),
                        })
                        .attach_printable("Error converting payout_id to PaymentId type")?;

                let payment_addr = payment_helpers::create_or_find_address_for_payment_by_request(
                    &state,
                    None,
                    payout.address_id.as_deref(),
                    merchant_id,
                    payout.customer_id.as_ref(),
                    platform.get_processor().get_key_store(),
                    &payout_id_as_payment_id_type,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .transpose()
                .and_then(|addr| {
                    addr.map_err(|err| {
                        let err_msg = format!(
                            "billing_address missing for address_id : {:?}",
                            payout.address_id
                        );
                        logger::warn!(?err, err_msg);
                    })
                    .ok()
                    .as_ref()
                    .map(domain_models::address::Address::from)
                    .map(payment_enums::Address::from)
                });

                pi_pa_tuple_vec.push((
                    payout.to_owned(),
                    payout_attempt.to_owned(),
                    domain_customer,
                    payment_addr,
                ));
            }
            Err(err) => {
                let err_msg = format!(
                    "failed while fetching payout_attempt for payout_id - {:?}",
                    payout.payout_id
                );
                logger::warn!(?err, err_msg);
            }
        }
    }

    let data: Vec<api::PayoutCreateResponse> = pi_pa_tuple_vec
        .into_iter()
        .map(ForeignFrom::foreign_from)
        .collect();

    let constraints = constraints.into();
    let active_payout_ids = db
        .filter_active_payout_ids_by_constraints(merchant_id, &constraints)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to filter active payout ids based on the constraints")?;

    let total_count = db
        .get_total_count_of_filtered_payouts(
            merchant_id,
            &active_payout_ids,
            profile_id_list,
            None,
            None,
            None,
            None,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get total count of filtered payouts")?;

    Ok(services::ApplicationResponse::Json(
        api::PayoutListResponse {
            size: data.len(),
            data,
            total_count: Some(total_count),
        },
    ))
}

#[cfg(feature = "olap")]
pub async fn payouts_filtered_list_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
    filters: payouts::PayoutListFilterConstraints,
) -> RouterResponse<payouts::PayoutListResponse> {
    let limit = filters.limit;
    validator::validate_payout_list_request_for_joins(limit)?;
    let db = state.store.as_ref();
    let constraints = filters.clone().into();
    let list: Vec<(
        storage::Payouts,
        storage::PayoutAttempt,
        Option<diesel_models::Customer>,
        Option<diesel_models::Address>,
    )> = db
        .filter_payouts_and_attempts(
            platform.get_processor().get_account().get_id(),
            &constraints,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;
    let list = core_utils::filter_objects_based_on_profile_id_list(profile_id_list.clone(), list);
    let data: Vec<api::PayoutCreateResponse> =
        join_all(list.into_iter().map(|(p, pa, customer, address)| async {
            let customer: Option<domain::Customer> = customer
                .async_and_then(|cust| async {
                    <domain::Customer as storage_impl::behaviour::Conversion>::convert_back(
                        &(&state).into(),
                        cust,
                        &(platform.get_processor().get_key_store().inner().clone()).key,
                        platform
                            .get_processor()
                            .get_key_store()
                            .merchant_id
                            .clone()
                            .into(),
                    )
                    .await
                    .map_err(|err| {
                        let msg = format!("failed to convert customer for id: {:?}", p.customer_id);
                        logger::warn!(?err, msg);
                    })
                    .ok()
                })
                .await;

            let payout_addr: Option<payment_enums::Address> = address
                .async_and_then(|addr| async {
                    <domain::Address as domain::behaviour::Conversion>::convert_back(
                        &(&state).into(),
                        addr,
                        &(platform.get_processor().get_key_store().inner().clone()).key,
                        platform
                            .get_processor()
                            .get_key_store()
                            .merchant_id
                            .clone()
                            .into(),
                    )
                    .await
                    .map(ForeignFrom::foreign_from)
                    .map_err(|err| {
                        let msg = format!("failed to convert address for id: {:?}", p.address_id);
                        logger::warn!(?err, msg);
                    })
                    .ok()
                })
                .await;

            Some((p, pa, customer, payout_addr))
        }))
        .await
        .into_iter()
        .flatten()
        .map(ForeignFrom::foreign_from)
        .collect();

    let active_payout_ids = db
        .filter_active_payout_ids_by_constraints(
            platform.get_processor().get_account().get_id(),
            &constraints,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to filter active payout ids based on the constraints")?;

    let total_count = db
        .get_total_count_of_filtered_payouts(
            platform.get_processor().get_account().get_id(),
            &active_payout_ids,
            profile_id_list,
            filters.connector.clone(),
            filters.currency.clone(),
            filters.status.clone(),
            filters.payout_method.clone(),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable_lazy(|| {
            format!(
                "Failed to fetch total count of filtered payouts for the given constraints - {filters:?}",

            )
        })?;

    Ok(services::ApplicationResponse::Json(
        api::PayoutListResponse {
            size: data.len(),
            data,
            total_count: Some(total_count),
        },
    ))
}

#[cfg(feature = "olap")]
pub async fn payouts_list_available_filters_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
    time_range: common_utils::types::TimeRange,
) -> RouterResponse<api::PayoutListFilters> {
    let db = state.store.as_ref();
    let payouts = db
        .filter_payouts_by_time_range_constraints(
            platform.get_processor().get_account().get_id(),
            &time_range,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;

    let payouts = core_utils::filter_objects_based_on_profile_id_list(profile_id_list, payouts);

    let filters = db
        .get_filters_for_payouts(
            payouts.as_slice(),
            platform.get_processor().get_account().get_id(),
            storage_enums::MerchantStorageScheme::PostgresOnly,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;

    Ok(services::ApplicationResponse::Json(
        api::PayoutListFilters {
            connector: filters.connector,
            currency: filters.currency,
            status: filters.status,
            payout_method: filters.payout_method,
        },
    ))
}

#[cfg(all(feature = "olap", feature = "payouts", feature = "v1"))]
pub async fn get_payout_filters_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
) -> RouterResponse<api::PayoutListFiltersV2> {
    let merchant_connector_accounts = if let services::ApplicationResponse::Json(data) =
        super::admin::list_payment_connectors(
            state,
            platform.get_processor().clone(),
            profile_id_list,
        )
        .await?
    {
        data
    } else {
        return Err(errors::ApiErrorResponse::InternalServerError.into());
    };

    let mut connector_map: HashMap<String, Vec<MerchantConnectorInfo>> = HashMap::new();
    let mut payout_method_map: HashSet<api_enums::PayoutType> = HashSet::new();

    merchant_connector_accounts
        .iter()
        .filter(|&merchant_connector_account| {
            merchant_connector_account.connector_type == api_enums::ConnectorType::PayoutProcessor
        })
        .for_each(|merchant_connector_account| {
            // populate connector map
            merchant_connector_account
                .connector_label
                .as_ref()
                .map(|label| {
                    let info = merchant_connector_account.to_merchant_connector_info(label);
                    connector_map
                        .entry(merchant_connector_account.get_connector_name().to_string())
                        .or_default()
                        .push(info);
                });

            // populate payout method type map
            merchant_connector_account
                .payment_methods_enabled
                .as_ref()
                .map(|payout_methods_enabled| {
                    payout_methods_enabled
                        .iter()
                        .for_each(|payout_method_enabled| {
                            if let Ok(payout_type) = api_enums::PayoutType::foreign_try_from(
                                payout_method_enabled.payment_method,
                            ) {
                                payout_method_map.insert(payout_type);
                            }
                        });
                });
        });

    Ok(services::ApplicationResponse::Json(
        api::PayoutListFiltersV2 {
            connector: connector_map,
            currency: api_enums::Currency::iter().collect(),
            status: api_enums::PayoutStatus::iter().collect(),
            payout_method: payout_method_map.into_iter().collect(),
        },
    ))
}

// ********************************************** HELPERS **********************************************
fn should_update_payout_attempt_routing(payout_attempt: &storage::PayoutAttempt) -> bool {
    payout_attempt.connector_request_reference_id.is_none()
        || payout_attempt.active_frm_id.is_some()
}

pub async fn call_connector_payout(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<()> {
    payout_data
        .payout_attempt
        .execution_kind
        .validate_normal_execution_kind()?;
    let payout_attempt = &payout_data.payout_attempt.to_owned();
    let payouts = &payout_data.payouts.to_owned();

    // fetch merchant connector account if not present
    if payout_data.merchant_connector_account.is_none()
        || payout_data.payout_attempt.merchant_connector_id.is_none()
    {
        let merchant_connector_account = get_mca_from_profile_id(
            state,
            platform,
            &payout_data.profile_id,
            &connector_data.connector_name.to_string(),
            payout_attempt
                .merchant_connector_id
                .clone()
                .or(connector_data.merchant_connector_id.clone())
                .as_ref(),
        )
        .await?;
        payout_data.payout_attempt.merchant_connector_id = merchant_connector_account.get_mca_id();
        payout_data.merchant_connector_account = Some(merchant_connector_account);
    }

    let connector_request_reference_id = core_utils::get_payout_connector_request_reference_id(
        connector_data,
        &payout_data.payout_attempt,
    );
    let connector_name = connector_data.connector_name.to_string();

    // Update routing and persist the request reference ID before calling the connector.
    if should_update_payout_attempt_routing(&payout_data.payout_attempt) {
        payout_data.payout_attempt.connector = Some(connector_name.clone());
        let updated_payout_attempt = storage::PayoutAttemptUpdate::UpdateRouting {
            connector: connector_name,
            routing_info: payout_data.payout_attempt.routing_info.clone(),
            merchant_connector_id: payout_data.payout_attempt.merchant_connector_id.clone(),
            connector_request_reference_id,
            active_frm_id: payout_data.payout_attempt.active_frm_id.clone(),
        };
        let db = &*state.store;
        payout_data.payout_attempt = db
            .update_payout_attempt(
                &payout_data.payout_attempt,
                updated_payout_attempt,
                payouts,
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error updating routing info in payout_attempt")?;
    };

    // Fetch / store payout_method_data
    if payout_data.payout_method_data.is_none() || payout_attempt.payout_token.is_none() {
        Box::pin(helpers::fetch_payout_method_data(
            state,
            payout_data,
            connector_data,
            platform,
        ))
        .await?;
    }

    #[cfg(feature = "v1")]
    let is_blocked = guards::is_payout_blocked(state, platform, payout_data, dimensions).await?;
    #[cfg(feature = "v2")]
    let is_blocked = false;

    if !is_blocked {
        Box::pin(run_payout_connector_flows(
            state,
            platform,
            header_payload,
            connector_data,
            payout_data,
            dimensions,
        ))
        .await?;
    }

    Ok(())
}

async fn run_payout_connector_flows(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<()> {
    let payouts = &payout_data.payouts.to_owned();

    // Fetch source_bank_data if not present
    if payout_data.source_bank_data.is_none() {
        payout_data.source_bank_data = helpers::SourceBankDataOperation::get_temp_source_bank_data(
            state,
            payout_data.payout_attempt.source_bank_data_token.clone(),
            payout_data.customer_details.as_ref().map(|customer| {
                #[cfg(feature = "v1")]
                {
                    customer.get_id().clone()
                }
                #[cfg(not(feature = "v1"))]
                {
                    customer.id.clone()
                }
            }),
            platform.get_processor().get_key_store(),
        )
        .await?;
    }
    // Eligibility flow
    Box::pin(complete_payout_eligibility(
        state,
        platform,
        header_payload.clone(),
        connector_data,
        payout_data,
    ))
    .await?;
    // Create customer flow
    Box::pin(complete_create_recipient(
        state,
        platform,
        header_payload.clone(),
        connector_data,
        payout_data,
    ))
    .await?;
    // Create customer's disbursement account flow
    Box::pin(complete_create_recipient_disburse_account(
        state,
        platform,
        header_payload.clone(),
        connector_data,
        payout_data,
    ))
    .await?;
    // Payout creation flow
    Box::pin(complete_create_payout(
        state,
        platform,
        header_payload.clone(),
        connector_data,
        payout_data,
    ))
    .await?;

    // Auto fulfillment flow
    let status = payout_data.payout_attempt.status;
    if payouts.auto_fulfill && status == storage_enums::PayoutStatus::RequiresFulfillment {
        Box::pin(fulfill_payout(
            state,
            platform,
            header_payload,
            connector_data,
            payout_data,
            dimensions,
        ))
        .await
        .attach_printable("Payout fulfillment failed for given Payout request")?;
    }

    Ok(())
}

pub async fn complete_create_recipient(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    let is_passthrough = payout_data
        .payout_method_data
        .as_ref()
        .is_some_and(|payout_method_data| payout_method_data.is_passthrough());

    if !payout_data.should_terminate
        && matches!(
            payout_data.payout_attempt.status,
            common_enums::PayoutStatus::RequiresCreation
                | common_enums::PayoutStatus::RequiresConfirmation
                | common_enums::PayoutStatus::RequiresPayoutMethodData
        )
        && connector_data
            .connector_name
            .supports_create_recipient(payout_data.payouts.payout_type, is_passthrough)
    {
        Box::pin(create_recipient(
            state,
            platform,
            header_payload,
            connector_data,
            payout_data,
        ))
        .await
        .attach_printable("Creation of customer failed")?;
    }

    Ok(())
}

#[cfg(feature = "v1")]
pub async fn create_recipient(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    let customer_details = payout_data.customer_details.to_owned();
    let connector_name = connector_data.connector_name.to_string();

    // Create the connector label using {profile_id}_{connector_name}
    let connector_label = format!(
        "{}_{}",
        payout_data.profile_id.get_string_repr(),
        connector_name
    );
    let (should_call_connector, _connector_customer_id) =
        helpers::should_call_payout_connector_create_customer(
            state,
            connector_data,
            &customer_details,
            &connector_label,
        );
    if should_call_connector {
        // 1. Form router data
        let router_data =
            core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
                .await?;

        let (gateway_context, updated_state) = decide_unified_connector_service_payout(
            state,
            platform,
            header_payload,
            &router_data,
            connector_data,
            payout_data,
        )
        .await?;

        // 2. Fetch connector integration details
        let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
            api::PoRecipient,
            types::PayoutsData,
            types::PayoutsResponseData,
        > = connector_data.connector.get_connector_integration();

        // 3. Call connector service
        let router_resp = payout_gateway::execute_payout_gateway(
            &updated_state,
            connector_integration,
            &router_data,
            payments::CallConnectorAction::Trigger,
            None,
            None,
            gateway_context.clone(),
        )
        .await
        .to_payout_failed_response()?;

        match router_resp.response {
            Ok(recipient_create_data) => {
                let db = &*updated_state.store;
                if let Some(customer) = customer_details {
                    if let Some(updated_customer) =
                        customers::update_connector_customer_in_customers(
                            &connector_label,
                            customer.connector_customer.as_ref(),
                            recipient_create_data.connector_payout_id.clone(),
                            platform.get_initiator(),
                        )
                        .await
                    {
                        #[cfg(feature = "v1")]
                        {
                            let customer_id = customer.get_id().to_owned();
                            payout_data.customer_details = Some(
                                db.update_customer_by_customer_id_merchant_id(
                                    customer_id,
                                    platform.get_processor().get_account().get_id().to_owned(),
                                    customer,
                                    updated_customer,
                                    platform.get_processor().get_key_store(),
                                    platform.get_processor().get_account().storage_scheme,
                                )
                                .await
                                .change_context(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable("Error updating customers in db")?,
                            );
                        }

                        #[cfg(feature = "v2")]
                        {
                            let customer_id = customer.get_id().clone();
                            payout_data.customer_details = Some(
                                db.update_customer_by_global_id(
                                    &updated_state.into(),
                                    &customer_id,
                                    customer,
                                    updated_customer,
                                    key_store,
                                    merchant_account.storage_scheme,
                                )
                                .await
                                .change_context(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable("Error updating customers in db")?,
                            );
                        }
                    }
                }

                // Add next step to ProcessTracker
                if recipient_create_data.should_add_next_step_to_process_tracker {
                    if payout_data.payout_attempt.execution_kind
                        == api_enums::PayoutExecutionKind::Normal
                    {
                        let schedule_time = common_utils::date_time::now().saturating_add(
                            Duration::seconds(consts::STRIPE_ACCOUNT_ONBOARDING_DELAY_IN_SECONDS),
                        );
                        add_external_account_addition_task(
                            &*updated_state.store,
                            payout_data,
                            schedule_time,
                            updated_state.conf.application_source,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable(
                            "Failed to add attach_payout_account_workflow to process tracker",
                        )?;
                    }

                    // Proxy tokens are request-scoped, so defer asynchronous resume.
                    let status = recipient_create_data
                        .status
                        .unwrap_or(api_enums::PayoutStatus::RequiresVendorAccountCreation);
                    let (error_code, error_message) = if status.is_payout_failure() {
                        (
                            recipient_create_data.error_code.clone(),
                            recipient_create_data.error_message.clone(),
                        )
                    } else {
                        (None, None)
                    };
                    let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                        connector_eligibility_reference_id: None,
                        connector_payout_id: payout_data
                            .payout_attempt
                            .connector_payout_id
                            .to_owned(),
                        status,
                        error_code,
                        error_message,
                        is_eligible: recipient_create_data.payout_eligible,
                        unified_code: None,
                        unified_message: None,
                        payout_connector_metadata: recipient_create_data
                            .payout_connector_metadata
                            .clone()
                            .or(payout_data.payout_attempt.payout_connector_metadata.clone()),
                        active_frm_id: None,
                    };
                    payout_data.payout_attempt = db
                        .update_payout_attempt(
                            &payout_data.payout_attempt,
                            updated_payout_attempt,
                            &payout_data.payouts,
                            platform.get_processor().get_account().storage_scheme,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Error updating payout_attempt in db")?;
                    payout_data.payouts = db
                        .update_payout(
                            &payout_data.payouts,
                            storage::PayoutsUpdate::StatusUpdate { status },
                            &payout_data.payout_attempt,
                            platform.get_processor().get_key_store(),
                            platform.get_processor().get_account().storage_scheme,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Error updating payouts in db")?;

                    // Helps callee functions skip the execution
                    payout_data.should_terminate = true;
                } else if let Some(status) = recipient_create_data.status {
                    let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                        connector_eligibility_reference_id: None,
                        connector_payout_id: payout_data
                            .payout_attempt
                            .connector_payout_id
                            .to_owned(),
                        status,
                        error_code: recipient_create_data.error_code.clone(),
                        error_message: recipient_create_data.error_message.clone(),
                        is_eligible: recipient_create_data.payout_eligible,
                        unified_code: None,
                        unified_message: None,
                        payout_connector_metadata: recipient_create_data
                            .payout_connector_metadata
                            .clone()
                            .or(payout_data.payout_attempt.payout_connector_metadata.clone()),
                        active_frm_id: None,
                    };
                    payout_data.payout_attempt = db
                        .update_payout_attempt(
                            &payout_data.payout_attempt,
                            updated_payout_attempt,
                            &payout_data.payouts,
                            platform.get_processor().get_account().storage_scheme,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Error updating payout_attempt in db")?;
                    payout_data.payouts = db
                        .update_payout(
                            &payout_data.payouts,
                            storage::PayoutsUpdate::StatusUpdate { status },
                            &payout_data.payout_attempt,
                            platform.get_processor().get_key_store(),
                            platform.get_processor().get_account().storage_scheme,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Error updating payouts in db")?;
                }
            }
            Err(err) => {
                let status = storage_enums::PayoutStatus::Failed;
                let (error_code, error_message) = (Some(err.code), Some(err.message));
                let (unified_code, unified_message) = helpers::get_gsm_record(
                    &updated_state,
                    error_code.clone(),
                    error_message.clone(),
                    payout_data.payout_attempt.connector.clone(),
                    consts::PAYOUT_FLOW_STR,
                    crate::consts::DEFAULT_SUBFLOW_STR,
                )
                .await
                .map_or(
                    (
                        Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                        Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                    ),
                    |gsm| (gsm.unified_code, gsm.unified_message),
                );
                let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                    connector_eligibility_reference_id: None,
                    connector_payout_id: payout_data.payout_attempt.connector_payout_id.to_owned(),
                    status,
                    error_code,
                    error_message,
                    is_eligible: None,
                    unified_code: unified_code
                        .map(UnifiedCode::try_from)
                        .transpose()
                        .change_context(errors::ApiErrorResponse::InvalidDataValue {
                            field_name: "unified_code".into(),
                        })?,
                    unified_message: unified_message
                        .map(UnifiedMessage::try_from)
                        .transpose()
                        .change_context(errors::ApiErrorResponse::InvalidDataValue {
                            field_name: "unified_message".into(),
                        })?,
                    payout_connector_metadata: payout_data
                        .payout_attempt
                        .payout_connector_metadata
                        .to_owned(),
                    active_frm_id: None,
                };
                let db = &*state.store;
                payout_data.payout_attempt = db
                    .update_payout_attempt(
                        &payout_data.payout_attempt,
                        updated_payout_attempt,
                        &payout_data.payouts,
                        platform.get_processor().get_account().storage_scheme,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Error updating payout_attempt in db")?;
                payout_data.payouts = db
                    .update_payout(
                        &payout_data.payouts,
                        storage::PayoutsUpdate::StatusUpdate { status },
                        &payout_data.payout_attempt,
                        platform.get_processor().get_key_store(),
                        platform.get_processor().get_account().storage_scheme,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Error updating payouts in db")?;
            }
        }
    }
    Ok(())
}

#[cfg(feature = "v2")]
pub async fn create_recipient(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    todo!()
}

pub async fn complete_payout_eligibility(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    let payout_attempt = &payout_data.payout_attempt.to_owned();

    if !payout_data.should_terminate
        && payout_attempt.is_eligible.is_none()
        && connector_data.connector_name.supports_payout_eligibility(
            payout_attempt.execution_kind,
            payout_data.payouts.payout_type,
        )
    {
        Box::pin(check_payout_eligibility(
            state,
            platform,
            header_payload,
            connector_data,
            payout_data,
        ))
        .await
        .attach_printable("Eligibility failed for given Payout request")?;
    }

    utils::when(
        !payout_attempt
            .is_eligible
            .unwrap_or(state.conf.payouts.payout_eligibility),
        || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: "Payout method data is invalid".to_string(),
            })
            .attach_printable("Payout data provided is invalid"))
        },
    )?;

    Ok(())
}

pub async fn check_payout_eligibility(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    // 1. Form Router data
    let router_data =
        core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
            .await?;

    // 2. Decide UCS vs Direct execution path for this flow.
    let (gateway_context, updated_state) = decide_unified_connector_service_payout(
        state,
        platform,
        header_payload,
        &router_data,
        connector_data,
        payout_data,
    )
    .await?;

    // 3. Fetch connector integration details
    let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
        api::PoEligibility,
        types::PayoutsData,
        types::PayoutsResponseData,
    > = connector_data.connector.get_connector_integration();

    // 4. Dispatch through the gateway (UCS for connectors that route there,
    //    Direct connector integration otherwise).
    let router_data_resp = payout_gateway::execute_payout_gateway(
        &updated_state,
        connector_integration,
        &router_data,
        payments::CallConnectorAction::Trigger,
        None,
        None,
        gateway_context.clone(),
    )
    .await
    .to_payout_failed_response()?;

    // 4. Process data returned by the connector
    let db = &*state.store;
    match router_data_resp.response {
        Ok(payout_response_data) => {
            let payout_attempt = &payout_data.payout_attempt;
            let status = payout_response_data
                .status
                .unwrap_or(payout_attempt.status.to_owned());
            let metadata = helpers::merge_connector_metadata(
                payout_data.payouts.metadata.clone(),
                payout_response_data.payout_connector_metadata.clone(),
            );
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: payout_response_data
                    .connector_eligibility_reference_id,
                connector_payout_id: payout_response_data.connector_payout_id,
                status,
                error_code: payout_response_data.error_code,
                error_message: payout_response_data.error_message,
                is_eligible: payout_response_data.payout_eligible,
                unified_code: None,
                unified_message: None,
                payout_connector_metadata: payout_response_data.payout_connector_metadata,
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusAndMetadataUpdate { status, metadata },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
        Err(err) => {
            let status = storage_enums::PayoutStatus::Failed;
            let (error_code, error_message) = (Some(err.code), Some(err.message));
            let (unified_code, unified_message) = helpers::get_gsm_record(
                state,
                error_code.clone(),
                error_message.clone(),
                payout_data.payout_attempt.connector.clone(),
                consts::PAYOUT_FLOW_STR,
                crate::consts::DEFAULT_SUBFLOW_STR,
            )
            .await
            .map_or(
                (
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                ),
                |gsm| (gsm.unified_code, gsm.unified_message),
            );
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_data.payout_attempt.connector_payout_id.to_owned(),
                status,
                error_code,
                error_message,
                is_eligible: Some(false),
                unified_code: unified_code
                    .map(UnifiedCode::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_code".into(),
                    })?,
                unified_message: unified_message
                    .map(UnifiedMessage::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_message".into(),
                    })?,
                payout_connector_metadata: payout_data
                    .payout_attempt
                    .payout_connector_metadata
                    .to_owned(),
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
    };

    Ok(())
}

pub async fn complete_create_payout(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    if !payout_data.should_terminate
        && matches!(
            payout_data.payout_attempt.status,
            storage_enums::PayoutStatus::RequiresCreation
                | storage_enums::PayoutStatus::RequiresConfirmation
                | storage_enums::PayoutStatus::RequiresPayoutMethodData
        )
    {
        if connector_data
            .connector_name
            .supports_instant_payout(payout_data.payouts.payout_type)
        {
            // create payout_object only in router
            let db = &*state.store;
            let payout_attempt = &payout_data.payout_attempt;
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_data.payout_attempt.connector_payout_id.clone(),
                status: storage::enums::PayoutStatus::RequiresFulfillment,
                error_code: None,
                error_message: None,
                is_eligible: None,
                unified_code: None,
                unified_message: None,
                payout_connector_metadata: payout_data
                    .payout_attempt
                    .payout_connector_metadata
                    .to_owned(),
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate {
                        status: storage::enums::PayoutStatus::RequiresFulfillment,
                    },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        } else {
            // create payout_object in connector as well as router
            Box::pin(create_payout(
                state,
                platform,
                header_payload,
                connector_data,
                payout_data,
            ))
            .await
            .attach_printable("Payout creation failed for given Payout request")?;
        }
    }
    Ok(())
}

pub async fn create_payout(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    // 1. Form Router data
    let mut router_data =
        core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
            .await?;

    let (gateway_context, updated_state) = decide_unified_connector_service_payout(
        state,
        platform,
        header_payload,
        &router_data,
        connector_data,
        payout_data,
    )
    .await?;

    // 2. Get/Create access token
    access_token::create_access_token(
        &updated_state,
        connector_data,
        platform,
        &mut router_data,
        payout_data.payouts.payout_type.to_owned(),
        &gateway_context,
    )
    .await?;

    // 4. Execute pretasks
    if helpers::should_continue_payout(&router_data) {
        complete_payout_quote_steps_if_required(&updated_state, connector_data, &mut router_data)
            .await?;
    };

    let connector_meta_data = router_data.connector_meta_data.clone();

    // 5. Call connector service (UCS or Direct based on execution path)
    let router_data_resp = match helpers::should_continue_payout(&router_data) {
        true => {
            let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
                api::PoCreate,
                types::PayoutsData,
                types::PayoutsResponseData,
            > = connector_data.connector.get_connector_integration();

            payout_gateway::execute_payout_gateway(
                &updated_state,
                connector_integration,
                &router_data,
                payments::CallConnectorAction::Trigger,
                None,
                None,
                gateway_context.clone(),
            )
            .await
            .to_payout_failed_response()?
        }
        false => router_data,
    };

    // 5. Process data returned by the connector
    let db = &*state.store;
    match router_data_resp.response {
        Ok(payout_response_data) => {
            let payout_attempt = &payout_data.payout_attempt;
            let status = payout_response_data
                .status
                .unwrap_or(payout_attempt.status.to_owned());
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_response_data.connector_payout_id,
                status,
                error_code: payout_response_data.error_code,
                error_message: payout_response_data.error_message,
                is_eligible: payout_response_data.payout_eligible,
                unified_code: None,
                unified_message: None,
                payout_connector_metadata: connector_meta_data.clone(),
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
        Err(err) => {
            let status = storage_enums::PayoutStatus::Failed;
            let (error_code, error_message) = (Some(err.code), Some(err.message));
            let (unified_code, unified_message) = helpers::get_gsm_record(
                state,
                error_code.clone(),
                error_message.clone(),
                payout_data.payout_attempt.connector.clone(),
                consts::PAYOUT_FLOW_STR,
                crate::consts::DEFAULT_SUBFLOW_STR,
            )
            .await
            .map_or(
                (
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                ),
                |gsm| (gsm.unified_code, gsm.unified_message),
            );
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_data.payout_attempt.connector_payout_id.to_owned(),
                status,
                error_code,
                error_message,
                is_eligible: None,
                unified_code: unified_code
                    .map(UnifiedCode::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_code".into(),
                    })?,
                unified_message: unified_message
                    .map(UnifiedMessage::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_message".into(),
                    })?,
                payout_connector_metadata: connector_meta_data,
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
    };

    Ok(())
}

async fn complete_payout_quote_steps_if_required<F>(
    state: &SessionState,
    connector_data: &api::ConnectorData,
    router_data: &mut types::RouterData<F, types::PayoutsData, types::PayoutsResponseData>,
) -> RouterResult<()> {
    if connector_data
        .connector_name
        .is_payout_quote_call_required()
    {
        let quote_router_data =
            types::PayoutsRouterData::foreign_from((router_data, router_data.request.clone()));
        let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
            api::PoQuote,
            types::PayoutsData,
            types::PayoutsResponseData,
        > = connector_data.connector.get_connector_integration();
        let router_data_resp = services::execute_connector_processing_step(
            state,
            connector_integration,
            &quote_router_data,
            payments::CallConnectorAction::Trigger,
            None,
            None,
        )
        .await
        .to_payout_failed_response()?;

        match router_data_resp.response.to_owned() {
            Ok(resp) => {
                router_data.quote_id = resp.connector_payout_id;
                router_data.connector_meta_data = resp.payout_connector_metadata;
            }
            Err(_err) => {
                router_data.response = router_data_resp.response;
            }
        };
    }
    Ok(())
}

#[cfg(feature = "v1")]
pub async fn complete_payout_retrieve(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_call_type: api::ConnectorCallType,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    match connector_call_type {
        api::ConnectorCallType::PreDetermined(routing_data) => {
            Box::pin(create_payout_retrieve(
                state,
                platform,
                header_payload,
                &routing_data.connector_data,
                payout_data,
            ))
            .await
            .attach_printable("Payout retrieval failed for given Payout request")?;
        }
        api::ConnectorCallType::Retryable(_) | api::ConnectorCallType::SessionMultiple(_) => {
            Err(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Payout retrieval not supported for given ConnectorCallType")?
        }
    }

    Ok(())
}

#[cfg(feature = "v2")]
pub async fn complete_payout_retrieve(
    state: &SessionState,
    platform: &domain::Platform,
    connector_call_type: api::ConnectorCallType,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    todo!()
}

pub async fn create_payout_retrieve(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    // 1. Form Router data
    let mut router_data =
        core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
            .await?;

    let (gateway_context, updated_state) = decide_unified_connector_service_payout(
        state,
        platform,
        header_payload,
        &router_data,
        connector_data,
        payout_data,
    )
    .await?;

    // 2. Get/Create access token
    access_token::create_access_token(
        &updated_state,
        connector_data,
        platform,
        &mut router_data,
        payout_data.payouts.payout_type.to_owned(),
        &gateway_context,
    )
    .await?;

    // 3. Call connector service
    let router_data_resp = match helpers::should_continue_payout(&router_data) {
        true => {
            let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
                api::PoSync,
                types::PayoutsData,
                types::PayoutsResponseData,
            > = connector_data.connector.get_connector_integration();

            payout_gateway::execute_payout_gateway(
                &updated_state,
                connector_integration,
                &router_data,
                payments::CallConnectorAction::Trigger,
                None,
                None,
                gateway_context.clone(),
            )
            .await
            .to_payout_failed_response()?
        }
        false => router_data,
    };

    // 4. Process data returned by the connector
    update_retrieve_payout_tracker(&updated_state, platform, payout_data, &router_data_resp)
        .await?;

    Ok(())
}

pub async fn update_retrieve_payout_tracker<F, T>(
    state: &SessionState,
    platform: &domain::Platform,
    payout_data: &mut PayoutData,
    payout_router_data: &types::RouterData<F, T, types::PayoutsResponseData>,
) -> RouterResult<()> {
    let db = &*state.store;
    match payout_router_data.response.as_ref() {
        Ok(payout_response_data) => {
            let payout_attempt = &payout_data.payout_attempt;
            let status = payout_response_data
                .status
                .unwrap_or(payout_attempt.status.to_owned());

            let updated_payout_attempt = if helpers::is_payout_err_state(status) {
                let (error_code, error_message) = (
                    payout_response_data.error_code.clone(),
                    payout_response_data.error_message.clone(),
                );
                let (unified_code, unified_message) = helpers::get_gsm_record(
                    state,
                    error_code.clone(),
                    error_message.clone(),
                    payout_data.payout_attempt.connector.clone(),
                    consts::PAYOUT_FLOW_STR,
                    crate::consts::DEFAULT_SUBFLOW_STR,
                )
                .await
                .map_or(
                    (
                        Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                        Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                    ),
                    |gsm| (gsm.unified_code, gsm.unified_message),
                );
                storage::PayoutAttemptUpdate::StatusUpdate {
                    connector_eligibility_reference_id: None,
                    connector_payout_id: payout_response_data.connector_payout_id.clone(),
                    status,
                    error_code,
                    error_message,
                    is_eligible: payout_response_data.payout_eligible,
                    unified_code: unified_code
                        .map(UnifiedCode::try_from)
                        .transpose()
                        .change_context(errors::ApiErrorResponse::InvalidDataValue {
                            field_name: "unified_code".into(),
                        })?,
                    unified_message: unified_message
                        .map(UnifiedMessage::try_from)
                        .transpose()
                        .change_context(errors::ApiErrorResponse::InvalidDataValue {
                            field_name: "unified_message".into(),
                        })?,
                    payout_connector_metadata: payout_response_data
                        .payout_connector_metadata
                        .clone(),
                    active_frm_id: None,
                }
            } else {
                storage::PayoutAttemptUpdate::StatusUpdate {
                    connector_eligibility_reference_id: None,
                    connector_payout_id: payout_response_data.connector_payout_id.clone(),
                    status,
                    error_code: None,
                    error_message: None,
                    is_eligible: payout_response_data.payout_eligible,
                    unified_code: None,
                    unified_message: None,
                    payout_connector_metadata: payout_response_data
                        .payout_connector_metadata
                        .clone(),
                    active_frm_id: None,
                }
            };

            payout_data.payout_attempt = db
                .update_payout_attempt(
                    payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
        Err(err) => {
            // log in case of error in retrieval
            logger::error!("Error in payout retrieval");
            // show error in the response of sync
            payout_data.payout_attempt.error_code = Some(err.code.to_owned());
            payout_data.payout_attempt.error_message = Some(err.message.to_owned());
        }
    };
    Ok(())
}

pub async fn complete_create_recipient_disburse_account(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    if !payout_data.should_terminate
        && matches!(
            payout_data.payout_attempt.status,
            storage_enums::PayoutStatus::RequiresVendorAccountCreation
                | storage_enums::PayoutStatus::RequiresCreation
        )
        && connector_data
            .connector_name
            .supports_vendor_disburse_account_create_for_payout()
        && helpers::should_create_connector_transfer_method(payout_data, connector_data)?.is_none()
    {
        Box::pin(create_recipient_disburse_account(
            state,
            platform,
            header_payload,
            connector_data,
            payout_data,
        ))
        .await
        .attach_printable("Creation of customer failed")?;
    }
    Ok(())
}

pub async fn create_recipient_disburse_account(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    // 1. Form Router data
    let router_data =
        core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
            .await?;

    let (gateway_context, updated_state) = decide_unified_connector_service_payout(
        state,
        platform,
        header_payload,
        &router_data,
        connector_data,
        payout_data,
    )
    .await?;

    // 2. Fetch connector integration details
    let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
        api::PoRecipientAccount,
        types::PayoutsData,
        types::PayoutsResponseData,
    > = connector_data.connector.get_connector_integration();

    // 3. Call connector service
    let router_data_resp = payout_gateway::execute_payout_gateway(
        &updated_state,
        connector_integration,
        &router_data,
        payments::CallConnectorAction::Trigger,
        None,
        None,
        gateway_context.clone(),
    )
    .await
    .to_payout_failed_response()?;

    // 4. Process data returned by the connector
    let db = &*updated_state.store;
    match router_data_resp.response {
        Ok(payout_response_data) => {
            let payout_attempt = &payout_data.payout_attempt;
            let status = payout_response_data
                .status
                .unwrap_or(payout_attempt.status.to_owned());
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_response_data.connector_payout_id.clone(),
                status,
                error_code: payout_response_data.error_code,
                error_message: payout_response_data.error_message,
                is_eligible: payout_response_data.payout_eligible,
                unified_code: None,
                unified_message: None,
                payout_connector_metadata: payout_response_data.payout_connector_metadata,
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;

            if let (
                true,
                Some(ref payout_method_data),
                Some(connector_payout_id),
                Some(customer_details),
                Some(merchant_connector_id),
            ) = (
                payout_data.payouts.recurring,
                payout_data.payout_method_data.clone(),
                payout_response_data.connector_payout_id.clone(),
                payout_data.customer_details.clone(),
                connector_data.merchant_connector_id.clone(),
            ) {
                let connector_mandate_details = HashMap::from([(
                    merchant_connector_id.clone(),
                    PayoutsMandateReferenceRecord {
                        transfer_method_id: Some(connector_payout_id),
                        connector_customer_id: None,
                    },
                )]);

                let common_connector_mandate = CommonMandateReference {
                    payments: None,
                    payouts: Some(PayoutsMandateReference(connector_mandate_details)),
                };

                let connector_mandate_details_value = common_connector_mandate
                    .get_mandate_details_value()
                    .map_err(|err| {
                        router_env::logger::error!(
                            "Failed to get get_mandate_details_value : {:?}",
                            err
                        );
                        errors::ApiErrorResponse::MandateUpdateFailed
                    })?;

                if let Some(pm_method) = payout_data.payment_method.clone() {
                    let pm_update =
                        diesel_models::PaymentMethodUpdate::ConnectorMandateDetailsUpdate {
                            #[cfg(feature = "v1")]
                            connector_mandate_details: Some(Secret::new(
                                connector_mandate_details_value,
                            )),

                            #[cfg(feature = "v2")]
                            connector_mandate_details: Some(common_connector_mandate),
                            last_modified_by: platform
                                .get_initiator()
                                .and_then(|initiator| initiator.to_created_by())
                                .map(|last_modified_by| last_modified_by.to_string()),
                        };

                    payout_data.payment_method = Some(
                        db.update_payment_method(
                            platform.get_processor().get_key_store(),
                            pm_method,
                            pm_update,
                            platform.get_processor().get_account().storage_scheme,
                            // Payout payment method writes are outside PM modular card compat.
                            None,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
                        .attach_printable("Unable to find payment method")?,
                    );
                } else {
                    #[cfg(feature = "v1")]
                    let customer_id = Some(customer_details.get_id().clone());

                    #[cfg(feature = "v2")]
                    let customer_id = customer_details.merchant_reference_id;

                    if let Some(customer_id) = customer_id {
                        helpers::save_payout_data_to_locker(
                            &updated_state,
                            payout_data,
                            &customer_id,
                            payout_method_data,
                            Some(connector_mandate_details_value),
                            platform,
                        )
                        .await
                        .attach_printable("Failed to save payout data to locker")?;
                    }
                };
            }
        }
        Err(err) => {
            let (error_code, error_message) = (Some(err.code), Some(err.message));
            let (unified_code, unified_message) = helpers::get_gsm_record(
                &updated_state,
                error_code.clone(),
                error_message.clone(),
                payout_data.payout_attempt.connector.clone(),
                consts::PAYOUT_FLOW_STR,
                crate::consts::DEFAULT_SUBFLOW_STR,
            )
            .await
            .map_or(
                (
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                ),
                |gsm| (gsm.unified_code, gsm.unified_message),
            );
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_data.payout_attempt.connector_payout_id.to_owned(),
                status: storage_enums::PayoutStatus::Failed,
                error_code,
                error_message,
                is_eligible: None,
                unified_code: unified_code
                    .map(UnifiedCode::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_code".into(),
                    })?,
                unified_message: unified_message
                    .map(UnifiedMessage::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_message".into(),
                    })?,
                payout_connector_metadata: payout_data
                    .payout_attempt
                    .payout_connector_metadata
                    .to_owned(),
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
        }
    };

    Ok(())
}

pub async fn cancel_payout(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<()> {
    // 1. Form Router data
    let router_data =
        core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
            .await?;

    let (gateway_context, updated_state) = decide_unified_connector_service_payout(
        state,
        platform,
        header_payload,
        &router_data,
        connector_data,
        payout_data,
    )
    .await?;

    // 2. Fetch connector integration details
    let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
        api::PoCancel,
        types::PayoutsData,
        types::PayoutsResponseData,
    > = connector_data.connector.get_connector_integration();

    // 3. Call connector service
    let router_data_resp = payout_gateway::execute_payout_gateway(
        &updated_state,
        connector_integration,
        &router_data,
        payments::CallConnectorAction::Trigger,
        None,
        None,
        gateway_context.clone(),
    )
    .await
    .to_payout_failed_response()?;

    // 4. Process data returned by the connector
    let db = &*updated_state.store;
    match router_data_resp.response {
        Ok(payout_response_data) => {
            let status = payout_response_data
                .status
                .unwrap_or(payout_data.payout_attempt.status.to_owned());
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_response_data.connector_payout_id,
                status,
                error_code: None,
                error_message: None,
                is_eligible: payout_response_data.payout_eligible,
                unified_code: None,
                unified_message: None,
                payout_connector_metadata: payout_response_data.payout_connector_metadata,
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
        Err(err) => {
            let status = storage_enums::PayoutStatus::Failed;
            let (error_code, error_message) = (Some(err.code), Some(err.message));
            let (unified_code, unified_message) = helpers::get_gsm_record(
                &updated_state,
                error_code.clone(),
                error_message.clone(),
                payout_data.payout_attempt.connector.clone(),
                consts::PAYOUT_FLOW_STR,
                crate::consts::DEFAULT_SUBFLOW_STR,
            )
            .await
            .map_or(
                (
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                ),
                |gsm| (gsm.unified_code, gsm.unified_message),
            );
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_data.payout_attempt.connector_payout_id.to_owned(),
                status,
                error_code,
                error_message,
                is_eligible: None,
                unified_code: unified_code
                    .map(UnifiedCode::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_code".into(),
                    })?,
                unified_message: unified_message
                    .map(UnifiedMessage::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_message".into(),
                    })?,
                payout_connector_metadata: payout_data
                    .payout_attempt
                    .payout_connector_metadata
                    .to_owned(),
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
    };

    Ok(())
}

pub async fn fulfill_payout(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<()> {
    // 1. Form Router data
    let mut router_data =
        core_utils::construct_payout_router_data(state, connector_data, platform, payout_data)
            .await?;

    let (gateway_context, updated_state) = decide_unified_connector_service_payout(
        state,
        platform,
        header_payload,
        &router_data,
        connector_data,
        payout_data,
    )
    .await?;

    // 2. Get/Create access token
    access_token::create_access_token(
        &updated_state,
        connector_data,
        platform,
        &mut router_data,
        payout_data.payouts.payout_type.to_owned(),
        &gateway_context,
    )
    .await?;

    // 3. Call connector service
    let db = &*state.store;
    let dimension_with_connector = dimensions.with_connector(connector_data.connector_name);
    let router_data_resp = match helpers::should_continue_payout(&router_data) {
        true => {
            // Proxy tokens are request-scoped, so do not schedule normal sync.
            if payout_data.payout_attempt.execution_kind == api_enums::PayoutExecutionKind::Normal {
                payout_sync::PayoutSyncWorkFlow::add_payout_sync_task_to_process_tracker(
                    &updated_state,
                    payout_data,
                    updated_state.conf.application_source,
                    &dimension_with_connector,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to add payout sync task to process tracker")?;
            }

            let connector_integration: services::BoxedPayoutConnectorIntegrationInterface<
                api::PoFulfill,
                types::PayoutsData,
                types::PayoutsResponseData,
            > = connector_data.connector.get_connector_integration();

            payout_gateway::execute_payout_gateway(
                &updated_state,
                connector_integration,
                &router_data,
                payments::CallConnectorAction::Trigger,
                None,
                None,
                gateway_context.clone(),
            )
            .await
            .to_payout_failed_response()?
        }
        false => router_data,
    };

    // 4. Process data returned by the connector
    match router_data_resp.response {
        Ok(payout_response_data) => {
            let status = payout_response_data
                .status
                .unwrap_or(payout_data.payout_attempt.status.to_owned());
            payout_data.payouts.status = status;
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_response_data.connector_payout_id,
                status,
                error_code: payout_response_data.error_code,
                error_message: payout_response_data.error_message,
                is_eligible: payout_response_data.payout_eligible,
                unified_code: None,
                unified_message: None,
                payout_connector_metadata: payout_response_data.payout_connector_metadata,
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
            if payout_data.payouts.recurring
                && payout_data.payouts.payout_method_id.clone().is_none()
            {
                let payout_method_data = payout_data
                    .payout_method_data
                    .clone()
                    .get_required_value("payout_method_data")?;

                if let Some(customer_id) = payout_data.payouts.customer_id.clone() {
                    helpers::save_payout_data_to_locker(
                        &updated_state,
                        payout_data,
                        &customer_id,
                        &payout_method_data,
                        None,
                        platform,
                    )
                    .await
                    .attach_printable("Failed to save payout data to locker")?;
                }
            }
        }
        Err(err) => {
            // Only explicit client errors establish that the payout failed. Keep all other
            // outcomes pending so the payout sync workflow can reconcile the final status.
            let status = match err.status_code {
                400..=499 => storage_enums::PayoutStatus::Failed,
                _ => storage_enums::PayoutStatus::Pending,
            };
            let (error_code, error_message) = (Some(err.code), Some(err.message));
            let (unified_code, unified_message) = helpers::get_gsm_record(
                &updated_state,
                error_code.clone(),
                error_message.clone(),
                payout_data.payout_attempt.connector.clone(),
                consts::PAYOUT_FLOW_STR,
                crate::consts::DEFAULT_SUBFLOW_STR,
            )
            .await
            .map_or(
                (
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_CODE.to_string()),
                    Some(crate::consts::DEFAULT_UNIFIED_ERROR_MESSAGE.to_string()),
                ),
                |gsm| (gsm.unified_code, gsm.unified_message),
            );
            let updated_payout_attempt = storage::PayoutAttemptUpdate::StatusUpdate {
                connector_eligibility_reference_id: None,
                connector_payout_id: payout_data.payout_attempt.connector_payout_id.to_owned(),
                status,
                error_code,
                error_message,
                is_eligible: None,
                unified_code: unified_code
                    .map(UnifiedCode::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_code".into(),
                    })?,
                unified_message: unified_message
                    .map(UnifiedMessage::try_from)
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InvalidDataValue {
                        field_name: "unified_message".into(),
                    })?,
                payout_connector_metadata: payout_data
                    .payout_attempt
                    .payout_connector_metadata
                    .to_owned(),
                active_frm_id: None,
            };
            payout_data.payout_attempt = db
                .update_payout_attempt(
                    &payout_data.payout_attempt,
                    updated_payout_attempt,
                    &payout_data.payouts,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payout_attempt in db")?;
            payout_data.payouts = db
                .update_payout(
                    &payout_data.payouts,
                    storage::PayoutsUpdate::StatusUpdate { status },
                    &payout_data.payout_attempt,
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error updating payouts in db")?;
        }
    };

    Ok(())
}

pub async fn trigger_webhook_and_handle_response(
    state: &SessionState,
    platform: &domain::Platform,
    payout_data: &PayoutData,
) -> RouterResponse<payouts::PayoutCreateResponse> {
    let response = response_handler(state, platform, payout_data).await?;
    utils::trigger_payouts_webhook(
        state,
        platform,
        &response,
        payout_data.payouts.created_by.as_ref(),
    )
    .await?;
    Ok(services::ApplicationResponse::Json(response))
}

pub async fn response_handler(
    state: &SessionState,
    platform: &domain::Platform,
    payout_data: &PayoutData,
) -> RouterResult<payouts::PayoutCreateResponse> {
    let payout_attempt = payout_data.payout_attempt.to_owned();
    let payouts = payout_data.payouts.to_owned();

    let payout_method_id: Option<String> = payout_data.payment_method.as_ref().map(|pm| {
        #[cfg(feature = "v1")]
        {
            pm.payment_method_id.clone()
        }

        #[cfg(feature = "v2")]
        {
            pm.id.clone().get_string_repr().to_string()
        }
    });

    let payout_link = payout_data.payout_link.to_owned();
    let billing_address = payout_data.billing_address.to_owned();
    let customer_details = payout_data.customer_details.to_owned();
    let customer_id = payouts.customer_id.clone();
    let billing = billing_address.map(From::from);

    let translated_unified_message = helpers::get_translated_unified_code_and_message(
        state,
        payout_attempt.unified_code.as_ref(),
        payout_attempt.unified_message.as_ref(),
        &payout_data.current_locale,
    )
    .await?;

    let additional_payout_method_data = payout_attempt.additional_payout_method_data.clone();

    let payout_method_data =
        additional_payout_method_data.map(payouts::PayoutMethodDataResponse::from);

    let frm_message = payout_data
        .fraud_check
        .clone()
        .map(api_models::payments::FrmMessage::foreign_from);

    let response = api::PayoutCreateResponse {
        payout_id: payouts.payout_id.to_owned(),
        merchant_id: platform.get_processor().get_account().get_id().to_owned(),
        merchant_order_reference_id: payout_attempt.merchant_order_reference_id.clone(),
        amount: payouts.amount,
        currency: payouts.destination_currency.to_owned(),
        connector: payout_attempt.connector,
        payout_type: payouts.payout_type.to_owned(),
        payout_method_data,
        source_bank_data: payout_attempt.additional_source_bank_data.clone(),
        billing,
        auto_fulfill: payouts.auto_fulfill,
        customer_id,
        email: customer_details.as_ref().and_then(|c| c.email.clone()),
        name: customer_details.as_ref().and_then(|c| c.name.clone()),
        phone: customer_details.as_ref().and_then(|c| c.phone.clone()),
        phone_country_code: customer_details
            .as_ref()
            .and_then(|c| c.phone_country_code.clone()),
        customer: customer_details
            .as_ref()
            .map(payment_api_types::CustomerDetailsResponse::foreign_from),
        client_secret: payouts.client_secret.to_owned(),
        return_url: payouts.return_url.to_owned(),
        business_country: payout_attempt.business_country,
        business_label: payout_attempt.business_label,
        description: payouts.description.to_owned(),
        billing_descriptor: payouts.billing_descriptor.to_owned(),
        entity_type: payouts.entity_type.to_owned(),
        recurring: payouts.recurring,
        metadata: payouts.metadata.clone(),
        funds_transfer_type: payouts.funds_transfer_type,
        purpose: payouts.purpose,
        sender_details: payouts.get_optional_sender_details().cloned(),
        merchant_connector_id: payout_attempt.merchant_connector_id.to_owned(),
        status: payout_attempt.status.to_owned(),
        error_message: payout_attempt.error_message.to_owned(),
        error_code: payout_attempt.error_code,
        frm_message,
        profile_id: payout_attempt.profile_id,
        created: Some(payouts.created_at),
        connector_transaction_id: payout_attempt.connector_payout_id,
        connector_eligibility_reference_id: payout_attempt.connector_eligibility_reference_id,
        priority: payouts.priority,
        attempts: payout_data.attempts.as_ref().map(|attempts| {
            attempts
                .iter()
                .map(|attempt| attempt.to_payout_attempt_response(&payouts))
                .collect()
        }),
        unified_code: payout_attempt.unified_code,
        unified_message: translated_unified_message,
        payout_link: payout_link
            .map(|payout_link| {
                url::Url::parse(payout_link.url.peek()).map(|link| PayoutLinkResponse {
                    payout_link_id: payout_link.link_id,
                    link: link.into(),
                })
            })
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to parse payout link's URL")?,
        payout_method_id,
    };

    Ok(response)
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn payout_create_db_entries(
    _state: &SessionState,
    _platform: &domain::Platform,
    _req: &payouts::PayoutCreateRequest,
    _payout_id: &str,
    _business_profile: domain::Profile,
    _stored_payout_method_data: Option<&payouts::PayoutMethodData>,
    _locale: &str,
    _customer: Option<&domain::Customer>,
    _payment_method: Option<PaymentMethod>,
    _dimesnions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    _execution_kind: api_enums::PayoutExecutionKind,
) -> RouterResult<PayoutData> {
    todo!()
}

// DB entries
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn payout_create_db_entries(
    state: &SessionState,
    platform: &domain::Platform,
    req: &payouts::PayoutCreateRequest,
    payout_id: &id_type::PayoutId,
    business_profile: domain::Profile,
    stored_payout_method_data: Option<&payouts::PayoutMethodData>,
    locale: &str,
    customer: Option<&domain::Customer>,
    payment_method: Option<PaymentMethod>,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    execution_kind: api_enums::PayoutExecutionKind,
) -> RouterResult<PayoutData> {
    let db = &*state.store;
    let merchant_id = platform.get_processor().get_account().get_id();
    let customer_id = customer.map(|cust| cust.get_id().clone());
    let profile_id = business_profile.get_id().to_owned();

    let payout_link = match req.payout_link {
        Some(true) => Some(
            create_payout_link(
                state,
                &business_profile,
                &customer_id
                    .clone()
                    .get_required_value("customer.id when payout_link is true")?,
                merchant_id,
                req,
                payout_id,
                locale,
            )
            .await?,
        ),
        _ => None,
    };

    // Get or create billing address
    let (billing_address, address_id) = helpers::resolve_billing_address_for_payout(
        state,
        req.billing.as_ref(),
        None,
        payment_method.as_ref(),
        platform,
        customer_id.as_ref(),
        payout_id,
    )
    .await?;

    // Make payouts entry
    let currency = req.currency.to_owned().get_required_value("currency")?;

    let (payout_method_id, payout_type) = match stored_payout_method_data {
        Some(payout_method_data) => (
            payment_method
                .as_ref()
                .map(|pm| pm.payment_method_id.clone()),
            Some(api_enums::PayoutType::foreign_try_from(payout_method_data)?),
        ),
        None => {
            (
                payment_method
                    .as_ref()
                    .map(|pm| pm.payment_method_id.clone()),
                match req.payout_type {
                    None => payment_method
                        .as_ref()
                        .and_then(|pm| pm.payment_method)
                        .map(|payment_method_enum| {
                            api_enums::PayoutType::foreign_try_from(payment_method_enum)
                                .change_context(errors::ApiErrorResponse::InvalidRequestData {
                                    message: format!(
                                        "PaymentMethod {payment_method_enum:?} is not supported for payouts"
                                    ),
                                })
                                .attach_printable("Failed to convert PaymentMethod to PayoutType")
                        })
                        .transpose()?,
                    payout_type => payout_type,
                },
            )
        }
    };

    let client_secret = utils::generate_id(
        consts::ID_LENGTH,
        format!("payout_{}_secret", payout_id.get_string_repr()).as_str(),
    );
    let sender_details = req
        .sender_details
        .clone()
        .async_map(|sender_details| async {
            core_utils::create_encrypted_data(
                &state.into(),
                platform.get_processor().get_key_store(),
                sender_details,
                common_utils::type_name!(storage::Payouts),
            )
            .await
        })
        .await
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to encrypt payout sender details")?
        .map(|encrypted_sender_details| {
            encrypted_sender_details
                .deserialize_inner_value(|value| value.parse_value("PayoutSenderDetails"))
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to parse payout sender details")?;
    let amount = MinorUnit::from(req.amount.unwrap_or(api::Amount::Zero));
    let status = if req.payout_method_data.is_some()
        || req.payout_token.is_some()
        || stored_payout_method_data.is_some()
        || execution_kind == api_enums::PayoutExecutionKind::ExternalVaultProxy
    {
        match req.confirm {
            Some(true) => storage_enums::PayoutStatus::RequiresCreation,
            _ => storage_enums::PayoutStatus::RequiresConfirmation,
        }
    } else {
        storage_enums::PayoutStatus::RequiresPayoutMethodData
    };

    let payouts_req = storage::PayoutsNew {
        payout_id: payout_id.clone(),
        merchant_id: merchant_id.to_owned(),
        customer_id: customer_id.to_owned(),
        address_id: address_id.to_owned(),
        payout_type,
        amount,
        destination_currency: currency,
        source_currency: currency,
        description: req.description.to_owned(),
        billing_descriptor: req.billing_descriptor.to_owned(),
        recurring: req.recurring.unwrap_or(false),
        auto_fulfill: req.auto_fulfill.unwrap_or(false),
        return_url: req.return_url.to_owned(),
        entity_type: req.entity_type.unwrap_or_default(),
        payout_method_id,
        profile_id: profile_id.to_owned(),
        attempt_count: 1,
        metadata: req.metadata.clone(),
        funds_transfer_type: req.funds_transfer_type,
        purpose: req.purpose,
        sender_details,
        confirm: req.confirm,
        payout_link_id: payout_link
            .clone()
            .map(|link_data| link_data.link_id.clone()),
        client_secret: Some(client_secret),
        priority: req.priority,
        organization_id: Some(
            platform
                .get_processor()
                .get_account()
                .get_org_id()
                .to_owned(),
        ),
        status,
        created_at: common_utils::date_time::now(),
        last_modified_at: common_utils::date_time::now(),
        processor_merchant_id: Some(platform.get_processor().get_account().get_id().clone()),
        created_by: platform
            .get_initiator()
            .and_then(|initiator| initiator.to_created_by()),
    };
    let payouts = db
        .insert_payout(
            payouts_req,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_duplicate_response(errors::ApiErrorResponse::DuplicatePayout {
            payout_id: payout_id.clone(),
        })
        .attach_printable("Error inserting payouts in db")?;
    // Make payout_attempt entry
    let payout_attempt_id = utils::get_payout_attempt_id(payout_id.get_string_repr(), 1);

    let customer_id_for_pm_data = customer_id.clone();
    let additional_pm_data_value = req
        .payout_method_data
        .clone()
        .or(stored_payout_method_data.cloned())
        .async_and_then(|payout_method_data| async move {
            helpers::get_additional_payout_data(
                &payout_method_data,
                state,
                dimensions,
                customer_id_for_pm_data.as_ref(),
            )
            .await
        })
        .await
        // If no payout method data in request but we have a stored payment method, populate from it
        .or_else(|| {
            payment_method.as_ref().and_then(|payment_method| {
                payment_method
                    .get_payment_methods_data()
                    .and_then(|pmd| pmd.get_additional_payout_method_data())
            })
        });

    let source_bank_data_token = helpers::SourceBankDataOperation::temp_store_source_bank_data(
        state,
        req.source_bank_data.clone(),
        customer_id.clone(),
        business_profile.intent_fulfillment_time,
        platform.get_processor().get_key_store(),
    )
    .await?;

    let additional_source_bank_data = req
        .source_bank_data
        .clone()
        .map(payout_method_utils::BankAdditionalData::from);

    let payout_attempt_req = storage::PayoutAttemptNew {
        connector_eligibility_reference_id: None,
        payout_attempt_id: payout_attempt_id.to_string(),
        payout_id: payout_id.clone(),
        additional_payout_method_data: additional_pm_data_value,
        merchant_id: merchant_id.to_owned(),
        merchant_order_reference_id: req.merchant_order_reference_id.clone(),
        status,
        business_country: req.business_country.to_owned(),
        business_label: req.business_label.to_owned(),
        payout_token: req.payout_token.to_owned(),
        profile_id: profile_id.to_owned(),
        customer_id: customer_id.clone(),
        address_id,
        connector: None,
        connector_payout_id: None,
        is_eligible: None,
        error_message: None,
        error_code: None,
        created_at: common_utils::date_time::now(),
        last_modified_at: common_utils::date_time::now(),
        merchant_connector_id: None,
        routing_info: None,
        unified_code: None,
        unified_message: None,
        payout_connector_metadata: None,
        processor_merchant_id: Some(platform.get_processor().get_account().get_id().clone()),
        created_by: platform
            .get_initiator()
            .and_then(|initiator| initiator.to_created_by()),
        source_bank_data_token,
        additional_source_bank_data,
        connector_request_reference_id: None,
        active_frm_id: None,
        execution_kind,
    };
    let payout_attempt = db
        .insert_payout_attempt(
            payout_attempt_req,
            &payouts,
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_duplicate_response(errors::ApiErrorResponse::DuplicatePayout {
            payout_id: payout_id.clone(),
        })
        .attach_printable("Error inserting payout_attempt in db")?;

    // Make PayoutData
    Ok(PayoutData {
        billing_address,
        business_profile,
        customer_details: customer.map(ToOwned::to_owned),
        merchant_connector_account: None,
        payouts,
        payout_attempt,
        payout_method_data: req
            .payout_method_data
            .as_ref()
            .cloned()
            .or(stored_payout_method_data.cloned()),
        external_vault_pmd: None,
        execution_context: proxy::PayoutExecutionContext::Normal,
        should_terminate: false,
        profile_id: profile_id.to_owned(),
        payout_link,
        current_locale: locale.to_string(),
        payment_method,
        connector_transfer_method_id: None,
        browser_info: req.browser_info.clone().map(Into::into),
        source_bank_data: req.source_bank_data.clone(),
        attempts: None,
        fraud_check: None,
        guard_data: None,
    })
}

#[cfg(feature = "v2")]
pub(crate) async fn make_payout_data(
    _state: &SessionState,
    _platform: &domain::Platform,
    _auth_profile_id: Option<id_type::ProfileId>,
    _req: &PayoutRequest,
    _locale: &str,
    _enforce_should_allow_payouts: bool,
) -> RouterResult<PayoutData> {
    todo!()
}

#[cfg(feature = "v1")]
/// Load payout data, checking the allowlist for mutation and standalone execution callers.
/// Retrieval, webhook delivery, and background status sync pass `false` to continue processing existing payouts.
pub(crate) async fn make_payout_data(
    state: &SessionState,
    platform: &domain::Platform,
    auth_profile_id: Option<id_type::ProfileId>,
    req: &PayoutRequest,
    locale: &str,
    enforce_should_allow_payouts: bool,
) -> RouterResult<PayoutData> {
    let db = &*state.store;
    let merchant_id = platform.get_processor().get_account().get_id();
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
    let payout_id = match req {
        PayoutRequest::Fulfill(action_request, _)
        | PayoutRequest::Cancel(action_request, _)
        | PayoutRequest::Webhook(action_request) => action_request.payout_id.clone(),
        PayoutRequest::Create(create_request) => create_request
            .payout_id
            .clone()
            .unwrap_or(id_type::PayoutId::generate()),
        PayoutRequest::Retrieve(retrieve_request) => retrieve_request.payout_id.clone(),
    };

    let browser_info = match req {
        PayoutRequest::Create(create_request) => {
            create_request.browser_info.clone().map(Into::into)
        }
        PayoutRequest::Fulfill(_, _)
        | PayoutRequest::Cancel(_, _)
        | PayoutRequest::Webhook(_)
        | PayoutRequest::Retrieve(_) => None,
    };

    let attempts = match req {
        PayoutRequest::Fulfill(_, _)
        | PayoutRequest::Cancel(_, _)
        | PayoutRequest::Webhook(_)
        | PayoutRequest::Create(_) => None,
        PayoutRequest::Retrieve(retrieve_request) => match retrieve_request.expand_attempts {
            Some(true) => db
                .find_payout_attempts_by_merchant_id_payout_id(
                    merchant_id,
                    &retrieve_request.payout_id,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
                .map_err(|err| {
                    let err_msg = format!(
                        "failed to fetch payout_attempts for payout_id: {:?}",
                        retrieve_request.payout_id
                    );
                    logger::error!(?err, err_msg);
                })
                .ok(),
            Some(false) | None => None,
        },
    };

    let payouts = db
        .find_payout_by_merchant_id_payout_id(
            merchant_id,
            &payout_id,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;

    core_utils::validate_profile_id_from_auth_layer(auth_profile_id, &payouts)?;

    if let PayoutRequest::Create(request) = req {
        validator::validate_payout_condition(
            request
                .merchant_id
                .as_ref()
                .is_some_and(|request_merchant_id| request_merchant_id != merchant_id),
            "Payout merchant does not match the authenticated merchant",
        )?;
        validator::validate_payout_condition(
            request
                .profile_id
                .as_ref()
                .is_some_and(|request_profile_id| request_profile_id != &payouts.profile_id),
            "Payout profile does not match the existing payout",
        )?;
        validator::validate_payout_method_source(request, payouts.payout_method_id.as_deref())?;
    }

    let payout_attempt_id =
        utils::get_payout_attempt_id(payouts.payout_id.get_string_repr(), payouts.attempt_count);

    let mut payout_attempt = db
        .find_payout_attempt_by_merchant_id_payout_id_payout_attempt_id(
            merchant_id,
            &payouts.payout_id,
            &payout_attempt_id,
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;

    let profile_id = payout_attempt.profile_id.clone();

    // Validate the persisted profile before checking its scope or accessing payout data.
    let business_profile =
        validate_and_get_business_profile(state, platform.get_processor(), &profile_id).await?;
    // Reject proxy mutations before normal method or locker resolution.
    payout_attempt
        .execution_kind
        .validate_persisted_execution_kind(req)?;

    // Validate the action and review enablement before resolving locker data or updating metadata.
    validator::validate_payout_request_status(
        state,
        &dimensions
            .with_organization_id(platform.get_processor().get_account().get_org_id().clone())
            .with_profile_id(profile_id.clone()),
        req,
        &payout_attempt.payout_id,
        payout_attempt.status,
    )
    .await?;

    let payment_method = payouts
        .payout_method_id
        .clone()
        .async_map(|pm_id| async move {
            db.find_payment_method(
                platform.get_processor().get_key_store(),
                &pm_id,
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
            .attach_printable("Unable to find payment method")
        })
        .await
        .transpose()?;

    match enforce_should_allow_payouts {
        true => {
            let requested_method_data = match req {
                PayoutRequest::Create(request) => request.payout_method_data.as_ref(),
                _ => None,
            };
            let payment_method_type = ShouldAllowPayouts::get_resolved_payment_method_type(
                requested_method_data,
                payment_method.as_ref(),
                payout_attempt.additional_payout_method_data.as_ref(),
            );
            ShouldAllowPayouts::ensure_payouts_enabled(
                state,
                platform,
                Some(&profile_id),
                payment_method_type,
            )
            .await
        }
        false => Ok(()),
    }?;

    let customer_id = payouts.customer_id.as_ref();

    // We have to do this because the function that is being used to create / get address is from payments
    // which expects a payment_id
    let payout_id_as_payment_id_type = id_type::PaymentId::try_from(std::borrow::Cow::Owned(
        payouts.payout_id.get_string_repr().to_string(),
    ))
    .change_context(errors::ApiErrorResponse::InvalidRequestData {
        message: "payout_id contains invalid data".to_string(),
    })
    .attach_printable("Error converting payout_id to PaymentId type")?;

    let billing_address = payment_helpers::create_or_find_address_for_payment_by_request(
        state,
        None,
        payouts.address_id.as_deref(),
        merchant_id,
        customer_id,
        platform.get_processor().get_key_store(),
        &payout_id_as_payment_id_type,
        platform.get_processor().get_account().storage_scheme,
    )
    .await?
    .map(|addr| domain_models::address::Address::from(&addr));

    let customer_details = req
        .get_customer_details_for_payout(state, platform, &payouts)
        .await?;
    let payout_method_data_req = match req {
        PayoutRequest::Create(create_request) => create_request.payout_method_data.to_owned(),
        PayoutRequest::Fulfill(_, _) | PayoutRequest::Cancel(_, _) | PayoutRequest::Webhook(_) => {
            match payout_attempt.payout_token.to_owned() {
                Some(payout_token) => {
                    let customer_id = customer_details
                        .as_ref()
                        .map(|cd| cd.get_id().to_owned())
                        .get_required_value("customer_id when payout_token is sent")?;
                    Box::pin(helpers::make_payout_method_data(
                        state,
                        None,
                        Some(&payout_token),
                        &customer_id,
                        platform.get_processor().get_account().get_id(),
                        payouts.payout_type,
                        platform.get_processor().get_key_store(),
                        None,
                        platform.get_processor().get_account().storage_scheme,
                    ))
                    .await?
                }
                None => None,
            }
        }
        PayoutRequest::Retrieve(_) => None,
    };

    let (source_bank_data, updated_additional_source_bank_data, updated_source_bank_data_token) =
        match req {
            PayoutRequest::Create(req) => {
                let source_bank_data_token =
                    helpers::SourceBankDataOperation::temp_store_source_bank_data(
                        state,
                        req.source_bank_data.clone(),
                        customer_id.cloned(),
                        business_profile.intent_fulfillment_time,
                        platform.get_processor().get_key_store(),
                    )
                    .await?;

                let additional_source_bank_data = req
                    .source_bank_data
                    .clone()
                    .map(payout_method_utils::BankAdditionalData::from);

                (
                    req.source_bank_data.to_owned(),
                    additional_source_bank_data,
                    source_bank_data_token,
                )
            }
            PayoutRequest::Fulfill(_, _)
            | PayoutRequest::Cancel(_, _)
            | PayoutRequest::Webhook(_) => match payout_attempt.source_bank_data_token.to_owned() {
                Some(source_bank_data_token) => {
                    let customer_id = customer_details
                        .as_ref()
                        .map(|cd| cd.get_id().to_owned())
                        .get_required_value("customer_id when payout_token is sent")?;
                    let source_bank_data =
                        helpers::SourceBankDataOperation::get_temp_source_bank_data(
                            state,
                            Some(source_bank_data_token),
                            Some(customer_id),
                            platform.get_processor().get_key_store(),
                        )
                        .await?;

                    (source_bank_data, None, None)
                }
                None => (None, None, None),
            },
            // Read-only proxy retrieval must not recover any temporary locker values.
            PayoutRequest::Retrieve(_)
                if payout_attempt.execution_kind
                    == api_enums::PayoutExecutionKind::ExternalVaultProxy =>
            {
                (None, None, None)
            }
            PayoutRequest::Retrieve(_) => {
                let requires_source_bank_data = payout_attempt
                    .connector
                    .as_deref()
                    .and_then(|connector| {
                        common_enums::connector_enums::Connector::from_str(connector).ok()
                    })
                    .is_some_and(|connector| {
                        connector.requires_source_bank_data_for_sync(payouts.payout_type)
                    });

                match (
                    requires_source_bank_data,
                    payout_attempt.source_bank_data_token.to_owned(),
                ) {
                    (true, Some(source_bank_data_token)) => {
                        let customer_id = customer_details
                            .as_ref()
                            .map(|cd| cd.get_id().to_owned())
                            .get_required_value("customer_id when payout_token is sent")?;
                        let source_bank_data =
                            helpers::SourceBankDataOperation::get_temp_source_bank_data(
                                state,
                                Some(source_bank_data_token),
                                Some(customer_id),
                                platform.get_processor().get_key_store(),
                            )
                            .await
                            .inspect_err(|error| {
                                logger::error!(?error, "Failed to retrieve source bank data")
                            })
                            .ok()
                            .flatten();

                        (source_bank_data, None, None)
                    }
                    _ => (None, None, None),
                }
            }
        };

    let dimensions = dimensions.with_profile_id(profile_id.clone());
    if let Some(payout_method_data) = payout_method_data_req.clone() {
        let additional_payout_method_data = helpers::get_additional_payout_data(
            &payout_method_data,
            state,
            &dimensions,
            customer_id,
        )
        .await;

        let update_additional_payout_method_data =
            storage::PayoutAttemptUpdate::AdditionalPayoutDataUpdate {
                additional_payout_method_data,
                additional_source_bank_data: updated_additional_source_bank_data,
                source_bank_data_token: updated_source_bank_data_token,
            };

        payout_attempt = db
            .update_payout_attempt(
                &payout_attempt,
                update_additional_payout_method_data,
                &payouts,
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error updating additional payout method data in payout_attempt")?;
    };

    let merchant_connector_account =
        if payout_attempt.connector.is_some() && payout_attempt.merchant_connector_id.is_some() {
            let connector_name = payout_attempt
                .connector
                .clone()
                .get_required_value("connector_name")?;
            Some(
                payment_helpers::get_merchant_connector_account(
                    state,
                    platform.get_processor(),
                    None,
                    &profile_id,
                    connector_name.as_str(),
                    payout_attempt.merchant_connector_id.as_ref(),
                )
                .await?,
            )
        } else {
            None
        };

    let payout_link = payouts
        .payout_link_id
        .clone()
        .async_map(|link_id| async move {
            db.find_payout_link_by_link_id(&link_id)
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error fetching payout links from db")
        })
        .await
        .transpose()?;

    let fraud_check = match &payout_attempt.active_frm_id {
        Some(active_frm_id) => db
            .find_fraud_check_by_frm_id(active_frm_id.clone())
            .await
            .to_not_found_response(errors::ApiErrorResponse::FraudCheckNotFound)
            .inspect_err(|error| logger::error!(?error, "Failed to fetch fraud check record"))
            .ok(),
        None => None,
    };

    Ok(PayoutData {
        billing_address,
        business_profile,
        customer_details,
        payouts,
        payout_attempt,
        payout_method_data: payout_method_data_req.to_owned(),
        external_vault_pmd: None,
        execution_context: proxy::PayoutExecutionContext::Normal,
        merchant_connector_account,
        should_terminate: false,
        profile_id,
        payout_link,
        current_locale: locale.to_string(),
        payment_method,
        connector_transfer_method_id: None,
        browser_info,
        source_bank_data,
        attempts,
        fraud_check,
        guard_data: None,
    })
}

pub async fn add_external_account_addition_task(
    db: &dyn StorageInterface,
    payout_data: &PayoutData,
    schedule_time: time::PrimitiveDateTime,
    application_source: common_enums::ApplicationSource,
) -> CustomResult<(), errors::StorageError> {
    let runner = storage::ProcessTrackerRunner::AttachPayoutAccountWorkflow;
    let task = "STRPE_ATTACH_EXTERNAL_ACCOUNT";
    let tag = ["PAYOUTS", "STRIPE", "ACCOUNT", "CREATE"];
    let process_tracker_id = pt_utils::get_process_tracker_id(
        runner,
        task,
        &payout_data.payout_attempt.payout_attempt_id,
        &payout_data.payout_attempt.merchant_id,
    );
    let tracking_data = api::PayoutRetrieveRequest {
        payout_id: payout_data.payouts.payout_id.to_owned(),
        force_sync: None,
        merchant_id: Some(payout_data.payouts.merchant_id.to_owned()),
        expand_attempts: None,
    };
    let process_tracker_entry = storage::ProcessTrackerNew::new(
        process_tracker_id,
        task,
        runner,
        tag,
        tracking_data,
        None,
        schedule_time,
        common_types::consts::API_VERSION,
        application_source,
    )
    .map_err(errors::StorageError::from)?;

    db.insert_process(process_tracker_entry).await?;
    Ok(())
}

async fn validate_and_get_business_profile(
    state: &SessionState,
    processor: &domain::Processor,
    profile_id: &id_type::ProfileId,
) -> RouterResult<domain::Profile> {
    if let Some(business_profile) = core_utils::validate_and_get_business_profile(
        state.accounts_store.as_ref(),
        processor,
        Some(profile_id),
    )
    .await?
    {
        Ok(business_profile)
    } else {
        state
            .accounts_store
            .find_business_profile_by_profile_id(processor.get_key_store(), profile_id)
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn create_payout_link(
    state: &SessionState,
    business_profile: &domain::Profile,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    req: &payouts::PayoutCreateRequest,
    payout_id: &id_type::PayoutId,
    locale: &str,
) -> RouterResult<PayoutLink> {
    let payout_link_config_req = req.payout_link_config.to_owned();

    // Fetch all configs
    let default_config = &state.conf.generic_link.payout_link;
    let profile_config = &business_profile.payout_link_config;
    let profile_ui_config = profile_config.as_ref().map(|c| c.config.ui_config.clone());
    let ui_config = payout_link_config_req
        .as_ref()
        .and_then(|config| config.ui_config.clone())
        .or(profile_ui_config);
    ui_config
        .validate_xss_or_sqli()
        .map_err(|message| report!(errors::ApiErrorResponse::InvalidRequestData { message }))?;

    let test_mode_in_config = payout_link_config_req
        .as_ref()
        .and_then(|config| config.test_mode)
        .or_else(|| profile_config.as_ref().and_then(|c| c.payout_test_mode));
    let is_test_mode_enabled = test_mode_in_config.unwrap_or(false);

    let allowed_domains = match (router_env::which(), is_test_mode_enabled) {
        // Throw error in case test_mode was enabled in production
        (Env::Production, true) => Err(report!(errors::ApiErrorResponse::LinkConfigurationError {
            message: "test_mode cannot be true for creating payout_links in production".to_string()
        })),
        // Send empty set of whitelisted domains
        (_, true) => {
            Ok(HashSet::new())
        },
        // Otherwise, fetch and use allowed domains from profile config
        (_, false) => {
            profile_config
            .as_ref()
            .map(|config| config.config.allowed_domains.to_owned())
            .get_required_value("allowed_domains")
            .change_context(errors::ApiErrorResponse::LinkConfigurationError {
                message:
                    "Payout links cannot be used without setting allowed_domains in profile. If you're using a non-production environment, you can set test_mode to true while in payout_link_config"
                        .to_string(),
            })
        }
    }?;

    // Form data to be injected in the link
    let (logo, merchant_name, theme) = match ui_config {
        Some(config) => (config.logo, config.merchant_name, config.theme),
        _ => (None, None, None),
    };
    let payout_link_config = GenericLinkUiConfig {
        logo,
        merchant_name,
        theme,
    };
    let client_secret = utils::generate_id(consts::ID_LENGTH, "payout_link_secret");
    let base_url = profile_config
        .as_ref()
        .and_then(|c| c.config.domain_name.as_ref())
        .map(|domain| format!("https://{domain}"))
        .unwrap_or(state.base_url.clone());
    let session_expiry = req
        .session_expiry
        .as_ref()
        .map_or(default_config.expiry, |expiry| *expiry);
    let url = format!(
        "{base_url}/payout_link/{}/{}?locale={}",
        merchant_id.get_string_repr(),
        payout_id.get_string_repr(),
        locale
    );
    let link = url::Url::parse(&url)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable_lazy(|| format!("Failed to form payout link URL - {url}"))?;
    let req_enabled_payment_methods = payout_link_config_req
        .as_ref()
        .and_then(|req| req.enabled_payment_methods.to_owned());
    let amount = req
        .amount
        .as_ref()
        .get_required_value("amount")
        .attach_printable("amount is a required value when creating payout links")?;
    let currency = req
        .currency
        .as_ref()
        .get_required_value("currency")
        .attach_printable("currency is a required value when creating payout links")?;
    let payout_link_id = core_utils::get_or_generate_id(
        "payout_link_id",
        &payout_link_config_req
            .as_ref()
            .and_then(|config| config.payout_link_id.clone()),
        "payout_link",
    )?;
    let form_layout = payout_link_config_req
        .as_ref()
        .and_then(|config| config.form_layout.to_owned())
        .or_else(|| {
            profile_config
                .as_ref()
                .and_then(|config| config.form_layout.to_owned())
        });

    let data = PayoutLinkData {
        payout_link_id: payout_link_id.clone(),
        customer_id: customer_id.clone(),
        payout_id: payout_id.clone(),
        link,
        client_secret: Secret::new(client_secret),
        session_expiry,
        ui_config: payout_link_config,
        enabled_payment_methods: req_enabled_payment_methods,
        amount: MinorUnit::from(*amount),
        currency: *currency,
        allowed_domains,
        form_layout,
        test_mode: test_mode_in_config,
    };

    create_payout_link_db_entry(state, merchant_id, &data, req.return_url.clone()).await
}

pub async fn create_payout_link_db_entry(
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    payout_link_data: &PayoutLinkData,
    return_url: Option<String>,
) -> RouterResult<PayoutLink> {
    let db: &dyn StorageInterface = &*state.store;

    let link_data = serde_json::to_value(payout_link_data)
        .map_err(|_| report!(errors::ApiErrorResponse::InternalServerError))
        .attach_printable("Failed to convert PayoutLinkData to Value")?;

    let payout_link = GenericLinkNew {
        link_id: payout_link_data.payout_link_id.to_string(),
        primary_reference: payout_link_data.payout_id.get_string_repr().to_string(),
        merchant_id: merchant_id.to_owned(),
        link_type: common_enums::GenericLinkType::PayoutLink,
        link_status: GenericLinkStatus::PayoutLink(PayoutLinkStatus::Initiated),
        link_data,
        url: payout_link_data.link.to_string().into(),
        return_url,
        expiry: common_utils::date_time::now()
            + Duration::seconds(payout_link_data.session_expiry.into()),
        ..Default::default()
    };

    db.insert_payout_link(payout_link)
        .await
        .to_duplicate_response(errors::ApiErrorResponse::GenericDuplicateError {
            message: "payout link already exists".to_string(),
        })
}

#[instrument(skip_all)]
pub async fn get_mca_from_profile_id(
    state: &SessionState,
    platform: &domain::Platform,
    profile_id: &id_type::ProfileId,
    connector_name: &str,
    merchant_connector_id: Option<&id_type::MerchantConnectorAccountId>,
) -> RouterResult<payment_helpers::MerchantConnectorAccountType> {
    let merchant_connector_account = payment_helpers::get_merchant_connector_account(
        state,
        platform.get_processor(),
        None,
        profile_id,
        connector_name,
        merchant_connector_id,
    )
    .await?;

    Ok(merchant_connector_account)
}

#[cfg(feature = "olap")]
pub async fn get_aggregates_for_payouts(
    state: SessionState,
    platform: domain::Platform,
    profile_id_list: Option<Vec<id_type::ProfileId>>,
    time_range: common_utils::types::TimeRange,
) -> RouterResponse<api_models::payouts::PayoutsAggregateResponse> {
    let db = state.store.as_ref();
    let intent_status_with_count = db
        .get_payout_intent_status_with_count(
            platform.get_processor().get_account().get_id(),
            profile_id_list,
            &time_range,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)?;

    let mut status_map: HashMap<common_enums::PayoutStatus, i64> =
        intent_status_with_count.into_iter().collect();
    for status in common_enums::PayoutStatus::iter() {
        status_map.entry(status).or_default();
    }

    Ok(services::ApplicationResponse::Json(
        api_models::payouts::PayoutsAggregateResponse {
            status_with_count: status_map,
        },
    ))
}

#[cfg(all(feature = "olap", feature = "payouts"))]
pub async fn payouts_manual_update_core(
    state: SessionState,
    req: api_models::payouts::PayoutsManualUpdateRequest,
) -> RouterResponse<api_models::payouts::PayoutsManualUpdateResponse> {
    if req.is_update_parameter_present() {
        let api_models::payouts::PayoutsManualUpdateRequest {
            payout_id,
            payout_attempt_id,
            merchant_id,
            status,
            error_code,
            error_message,
            connector_payout_id,
        } = req;

        let key_store_master_key = state.store.get_master_key().to_vec().into();
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
            .await
            .to_not_found_response(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error while fetching the key store by merchant_id")?;

        let merchant_account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
            .attach_printable("Error while fetching the merchant_account by merchant_id")?;

        let payout_attempt = state
            .store
            .find_payout_attempt_by_merchant_id_payout_id_payout_attempt_id(
                &merchant_id,
                &payout_id,
                &payout_attempt_id,
                merchant_account.storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)
            .attach_printable(
                "Error while fetching the payout_attempt by merchant_id and attempt_id",
            )?;

        let payouts = state
            .store
            .find_payout_by_merchant_id_payout_id(
                &merchant_id,
                &payout_id,
                &key_store,
                merchant_account.storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)
            .attach_printable("Error while fetching the payout by merchant_id and payout_id")?;

        let option_gsm = if let Some(((code, message), connector_name)) = error_code
            .as_ref()
            .zip(error_message.as_ref())
            .zip(payout_attempt.connector.as_ref())
        {
            helpers::get_gsm_record(
                &state,
                Some(code.to_string()),
                Some(message.to_string()),
                Some(connector_name.to_string()),
                consts::PAYOUT_FLOW_STR,
                payout_consts::DEFAULT_SUBFLOW_STR,
            )
            .await
        } else {
            None
        };

        // Update the payout_attempt
        let attempt_update = storage::PayoutAttemptUpdate::ManualUpdate {
            status,
            error_code: error_code.clone(),
            error_message: error_message.clone(),
            unified_code: option_gsm
                .as_ref()
                .and_then(|gsm| gsm.unified_code.clone())
                .and_then(|unified_code| UnifiedCode::try_from(unified_code).ok()),
            unified_message: option_gsm
                .and_then(|gsm| gsm.unified_message)
                .and_then(|unified_code| UnifiedMessage::try_from(unified_code).ok()),
            connector_payout_id: connector_payout_id.clone(),
        };

        let updated_payout_attempt = state
            .store
            .update_payout_attempt(
                &payout_attempt,
                attempt_update,
                &payouts,
                merchant_account.storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)
            .attach_printable("Error while updating the payout_attempt")?;

        let active_attempt_id =
            utils::get_payout_attempt_id(payout_id.get_string_repr(), payouts.attempt_count);

        // If the payout_attempt is the active attempt for the payout, update the payout status
        if active_attempt_id == payout_attempt_id {
            let payout_update = storage::PayoutsUpdate::ManualUpdate { status };
            state
                .store
                .update_payout(
                    &payouts,
                    payout_update,
                    &updated_payout_attempt,
                    &key_store,
                    merchant_account.storage_scheme,
                )
                .await
                .to_not_found_response(errors::ApiErrorResponse::PayoutNotFound)
                .attach_printable("Error while updating payout")?;
        }

        Ok(services::ApplicationResponse::Json(
            api_models::payouts::PayoutsManualUpdateResponse {
                payout_id: updated_payout_attempt.payout_id,
                payout_attempt_id: updated_payout_attempt.payout_attempt_id,
                merchant_id: updated_payout_attempt.merchant_id,
                attempt_status: updated_payout_attempt.status,
                error_code,
                error_message,
                connector_payout_id,
            },
        ))
    } else {
        Err(errors::ApiErrorResponse::UnprocessableEntity {
            message: "Request must contain atleast one parameter to update".to_string(),
        }
        .into())
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn decide_unified_connector_service_payout<F: Clone>(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    router_data: &types::RouterData<F, types::PayoutsData, types::PayoutsResponseData>,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<(gateway_context::RouterGatewayContext, SessionState)> {
    match payout_data.payout_attempt.execution_kind {
        api_enums::PayoutExecutionKind::ExternalVaultProxy => {
            let context = proxy::ExternalVaultPayout { state, platform }
                .proxy_gateway_context(header_payload, connector_data, payout_data)
                .await?;
            update_gateway_system_in_payout_metadata(
                payout_data,
                common_enums::GatewaySystem::UnifiedConnectorService,
            )?;
            Ok((context, state.clone()))
        }
        api_enums::PayoutExecutionKind::Normal => {
            decide_normal_payout_gateway(
                state,
                platform,
                header_payload,
                router_data,
                connector_data,
                payout_data,
            )
            .await
        }
    }
}

#[cfg(feature = "v1")]
async fn decide_normal_payout_gateway<F: Clone>(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    router_data: &types::RouterData<F, types::PayoutsData, types::PayoutsResponseData>,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<(gateway_context::RouterGatewayContext, SessionState)> {
    // Extract previous gateway from payment data
    let previous_gateway = extract_gateway_system_from_payouts(payout_data);

    let (execution_path, updated_state, rollout_result) = should_call_unified_connector_service(
        state,
        platform.get_processor(),
        router_data,
        previous_gateway,
        common_enums::enums::CallConnectorAction::Trigger,
        None,
        common_enums::TransactionType::Payout,
    )
    .await?;

    let lineage_ids = grpc_client::LineageIds::new(
        payout_data.payouts.merchant_id.clone(),
        payout_data.profile_id.clone(),
    );

    let execution_mode = match execution_path {
        common_enums::enums::ExecutionPath::UnifiedConnectorService => {
            common_enums::enums::ExecutionMode::Primary
        }
        common_enums::enums::ExecutionPath::ShadowUnifiedConnectorService => {
            common_enums::enums::ExecutionMode::Shadow
        }
        // ExecutionMode is irrelevant for Direct path in this context
        common_enums::enums::ExecutionPath::Direct => {
            common_enums::enums::ExecutionMode::NotApplicable
        }
    };

    let merchant_connector_account = match payout_data.merchant_connector_account.clone() {
        Some(mca) => mca,
        None => {
            // If not present, perform the async fetch
            get_mca_from_profile_id(
                state,
                platform,
                &payout_data.profile_id,
                &connector_data.connector_name.to_string(),
                payout_data
                    .payout_attempt
                    .merchant_connector_id
                    .as_ref() // Use as_ref() directly on the existing Option
                    .or(connector_data.merchant_connector_id.as_ref()),
            )
            .await?
        }
    };

    let gateway_context = gateway_context::RouterGatewayContext {
        creds_identifier: None,
        processor: platform.get_processor().clone(),
        header_payload: header_payload.clone(),
        lineage_ids,
        connector_account_identifiers: payout_data
            .payout_attempt
            .merchant_connector_id
            .as_ref()
            .map(|merchant_connector_id| {
                unified_connector_service::connector_config::ConnectorAccountIdentifiers {
                    merchant_id: payout_data.payouts.merchant_id.clone(),
                    profile_id: payout_data.profile_id.clone(),
                    merchant_connector_id: merchant_connector_id.clone(),
                }
            }),
        merchant_connector_account,
        execution_path,
        kill_switch_enabled: rollout_result.kill_switch_enabled,
        kill_switch_threshold: rollout_result.kill_switch_threshold,
        connector_decline_threshold: rollout_result.connector_decline_threshold,
        rollout_scope: rollout_result.rollout_scope.clone(),
        execution_mode,
        payout_execution_context: payout_data.execution_context.clone(),
    };
    // Update feature metadata to track Direct routing usage for stickiness
    update_gateway_system_in_payout_metadata(payout_data, gateway_context.get_gateway_system())?;
    Ok((gateway_context, updated_state))
}

/// Extracts the gateway system from the payout's metadata.
/// Returns None if metadata is missing, corrupted, or doesn't contain gateway_system.
pub fn extract_gateway_system_from_payouts(
    payout_data: &PayoutData,
) -> Option<common_enums::GatewaySystem> {
    #[cfg(feature = "v1")]
    {
        payout_data.payouts.metadata.as_ref().and_then(|metadata| {
            match serde_json::from_value::<FeatureMetadata>(metadata.clone().expose()) {
                Ok(feature_metadata) => feature_metadata.gateway_system,
                Err(err) => {
                    router_env::logger::warn!(
                        "Failed to parse payout metadata for gateway_system extraction: {}",
                        err
                    );
                    None
                }
            }
        })
    }
    #[cfg(feature = "v2")]
    {
        None // V2 does not use feature metadata for gateway system tracking
    }
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn decide_unified_connector_service_payout<F: Clone>(
    state: &SessionState,
    platform: &domain::Platform,
    header_payload: HeaderPayload,
    router_data: &types::RouterData<F, types::PayoutsData, types::PayoutsResponseData>,
    connector_data: &api::ConnectorData,
    payout_data: &mut PayoutData,
) -> RouterResult<(gateway_context::RouterGatewayContext, SessionState)> {
    todo!()
}

/// Updates the payout intent's metadata to track the gateway system being used.
/// Merges gateway_system into the existing metadata map so merchant-provided fields are preserved.
#[cfg(feature = "v1")]
pub fn update_gateway_system_in_payout_metadata(
    payout_data: &mut PayoutData,
    gateway_system: common_enums::GatewaySystem,
) -> RouterResult<()> {
    let gateway_system_metadata = FeatureMetadata {
        gateway_system: Some(gateway_system),
        ..Default::default()
    };

    let gateway_system_metadata_value = serde_json::to_value(gateway_system_metadata)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize gateway_system metadata")?;

    let mut metadata = payout_data
        .payouts
        .metadata
        .as_ref()
        .map(|metadata| {
            metadata.peek().as_object().cloned().unwrap_or_else(|| {
                router_env::logger::warn!(
                    "Payout metadata is not a JSON object; gateway_system will be written to a fresh map"
                );
                serde_json::Map::new()
            })
        })
        .unwrap_or_default();

    if let Some(gateway_system_metadata) = gateway_system_metadata_value.as_object() {
        metadata.extend(gateway_system_metadata.clone());
    }

    payout_data.payouts.metadata = Some(Secret::new(serde_json::Value::Object(metadata)));

    Ok(())
}
