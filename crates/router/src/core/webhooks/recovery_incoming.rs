use std::{collections::HashMap, marker::PhantomData, str::FromStr};

use api_models::{enums as api_enums, payments as api_payments, webhooks};
use common_utils::{
    ext_traits::{AsyncExt, ValueExt},
    id_type,
};
use diesel_models::process_tracker as storage;
use error_stack::{report, ResultExt};
use futures::stream::SelectNextSome;
use hyperswitch_domain_models::{
    gsm::GatewayStatusMap,
    payments as domain_payments,
    revenue_recovery::{self, RecoveryPaymentIntent},
    router_data_v2::flow_common_types,
    router_flow_types,
    router_request_types::revenue_recovery as revenue_recovery_request,
    router_response_types::revenue_recovery as revenue_recovery_response,
    types as router_types,
};
use hyperswitch_interfaces::webhooks as interface_webhooks;
use hyperswitch_masking::{PeekInterface, Secret};
use router_env::{instrument, logger, tracing};
use services::kafka;
use storage::business_status;

use crate::{
    consts,
    core::{
        self, admin,
        errors::{self, CustomResult},
        payments::{self, helpers},
        revenue_recovery::retry_stats,
    },
    db::errors::RevenueRecoveryError,
    routes::{app::ReqState, metrics, SessionState},
    services::{
        self,
        connector_integration_interface::{self, RouterDataConversion},
    },
    types::{
        self, api, domain,
        storage::{
            revenue_recovery as storage_revenue_recovery,
            revenue_recovery_redis_operation::{
                CustomerPaymentRecord, LastTransactionDetails, PaymentProcessorTokenDetails,
                PaymentProcessorTokenStatus, RedisTokenManager,
            },
        },
        transformers::ForeignFrom,
    },
    workflows::revenue_recovery as revenue_recovery_flow,
};
#[cfg(feature = "v2")]
pub const REVENUE_RECOVERY: &str = "revenue_recovery";

#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
#[cfg(feature = "revenue_recovery")]
pub async fn recovery_incoming_webhook_flow(
    state: SessionState,
    platform: domain::Platform,
    business_profile: domain::Profile,
    source_verified: bool,
    connector_enum: &connector_integration_interface::ConnectorEnum,
    billing_connector_account: hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
    connector_name: &str,
    request_details: &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
    event_type: webhooks::IncomingWebhookEvent,
    req_state: ReqState,
    object_ref_id: &webhooks::ObjectReferenceId,
) -> CustomResult<webhooks::WebhookResponseTracker, errors::RevenueRecoveryError> {
    // Source verification is necessary for revenue recovery webhooks flow since We don't have payment intent/attempt object created before in our system.
    common_utils::fp_utils::when(!source_verified, || {
        Err(report!(
            errors::RevenueRecoveryError::WebhookAuthenticationFailed
        ))
    })?;

    if business_profile.revenue_recovery_trigger_model
        == common_enums::RevenueRecoveryTriggerModel::ExternalTriggers
    {
        logger::info!(
            profile_id = ?business_profile.get_id(),
            "Ignoring the billing connector webhook of a profile whose retries the merchant triggers"
        );
        return Ok(webhooks::WebhookResponseTracker::NoEffect);
    }

    let connector = api_enums::Connector::from_str(connector_name)
        .change_context(errors::RevenueRecoveryError::InvoiceWebhookProcessingFailed)
        .attach_printable_lazy(|| format!("unable to parse connector name {connector_name:?}"))?;

    let billing_connectors_with_invoice_sync_call = &state.conf.billing_connectors_invoice_sync;

    let should_billing_connector_invoice_api_called = billing_connectors_with_invoice_sync_call
        .billing_connectors_which_requires_invoice_sync_call
        .contains(&connector);

    let billing_connectors_with_payment_sync_call = &state.conf.billing_connectors_payment_sync;

    let should_billing_connector_payment_api_called = billing_connectors_with_payment_sync_call
        .billing_connectors_which_require_payment_sync
        .contains(&connector);

    let billing_connector_payment_details =
        BillingConnectorPaymentsSyncResponseData::get_billing_connector_payment_details(
            should_billing_connector_payment_api_called,
            &state,
            &platform,
            &billing_connector_account,
            connector_name,
            object_ref_id,
        )
        .await?;

    let invoice_id = billing_connector_payment_details
        .clone()
        .map(|data| data.merchant_reference_id);

    let billing_connector_invoice_details =
        BillingConnectorInvoiceSyncResponseData::get_billing_connector_invoice_details(
            should_billing_connector_invoice_api_called,
            &state,
            &platform,
            &billing_connector_account,
            connector_name,
            invoice_id,
        )
        .await?;

    // Checks whether we have data in billing_connector_invoice_details , if it is there then we construct revenue recovery invoice from it else it takes from webhook
    let invoice_details = RevenueRecoveryInvoice::get_recovery_invoice_details(
        connector_enum,
        request_details,
        billing_connector_invoice_details.as_ref(),
    )?
    .with_default_partial_authorization(
        billing_connector_account.is_partial_authorization_enabled(),
    );

    let is_event_recovery_transaction_event = event_type.is_recovery_transaction_event();

    // Resolve the gateway before persistence to avoid creating records for an unmapped account.
    let resolved_transaction_details = if is_event_recovery_transaction_event {
        let invoice_transaction_details =
            RevenueRecoveryAttempt::get_recovery_invoice_transaction_details(
                connector_enum,
                request_details,
                billing_connector_payment_details.as_ref(),
                &invoice_details.0,
            )?;

        let payment_merchant_connector_account = invoice_transaction_details
            .find_payment_merchant_connector_account(
                &state,
                platform.get_processor().get_key_store(),
                &billing_connector_account,
            )
            .await?;

        Some((
            invoice_transaction_details,
            payment_merchant_connector_account,
        ))
    } else {
        None
    };

    let grace_period_days = billing_connector_account
        .get_grace_period_days()
        .ok_or(report!(
            errors::RevenueRecoveryError::GracePeriodDaysFetchFailed
        ))?;

    // Fetch the intent using merchant reference id, if not found create new intent.
    let payment_intent = invoice_details
        .get_payment_intent(&state, &req_state, &platform, &business_profile)
        .await
        .transpose()
        .async_unwrap_or_else(|| async {
            invoice_details
                .create_payment_intent(&state, &req_state, &platform, &business_profile)
                .await
        })
        .await?;

    let (recovery_attempt_from_payment_attempt, recovery_intent_from_payment_attempt) =
        RevenueRecoveryAttempt::get_recovery_payment_attempt(
            resolved_transaction_details,
            &billing_connector_account,
            grace_period_days,
            &state,
            &req_state,
            &platform,
            &business_profile,
            &payment_intent,
        )
        .await?;

    // Publish event to Kafka
    if let Some(ref attempt) = recovery_attempt_from_payment_attempt {
        // Passing `platform` here
        let recovery_payment_tuple =
            &RecoveryPaymentTuple::new(&recovery_intent_from_payment_attempt, attempt);
        if let Err(e) = RecoveryPaymentTuple::publish_revenue_recovery_event_to_kafka(
            &state,
            recovery_payment_tuple,
            None,
        )
        .await
        {
            logger::error!(
                "Failed to publish revenue recovery event to kafka : {:?}",
                e
            );
        };
    }

    let attempt_triggered_by = recovery_attempt_from_payment_attempt
        .as_ref()
        .and_then(|attempt| attempt.get_attempt_triggered_by());

    let recovery_action = RecoveryAction {
        action: RecoveryAction::get_action(event_type, attempt_triggered_by),
    };

    if recovery_action.is_invalid_action() {
        logger::info!("No recovery action needed for this event type");
        return Ok(webhooks::WebhookResponseTracker::NoEffect);
    }

    let mca_retry_threshold = billing_connector_account
        .get_retry_threshold()
        .ok_or(report!(
            errors::RevenueRecoveryError::BillingThresholdRetryCountFetchFailed
        ))?;

    // Default to 0 for newly created payment intents that have no feature_metadata yet
    let intent_retry_count = recovery_intent_from_payment_attempt
        .feature_metadata
        .as_ref()
        .and_then(|metadata| metadata.get_retry_count())
        .unwrap_or(0);

    logger::info!("Intent retry count: {:?}", intent_retry_count);
    recovery_action
        .handle_action(
            &state,
            &business_profile,
            &platform,
            &billing_connector_account,
            mca_retry_threshold,
            intent_retry_count,
            &(
                recovery_attempt_from_payment_attempt,
                recovery_intent_from_payment_attempt,
            ),
        )
        .await
}

#[allow(clippy::too_many_arguments)]
async fn handle_schedule_failed_payment(
    billing_connector_account: &domain::MerchantConnectorAccount,
    intent_retry_count: u16,
    mca_retry_threshold: u16,
    state: &SessionState,
    platform: &domain::Platform,
    payment_attempt_with_recovery_intent: &(
        Option<revenue_recovery::RecoveryPaymentAttempt>,
        revenue_recovery::RecoveryPaymentIntent,
    ),
    business_profile: &domain::Profile,
    revenue_recovery_retry: api_enums::RevenueRecoveryAlgorithmType,
) -> CustomResult<webhooks::WebhookResponseTracker, errors::RevenueRecoveryError> {
    let (recovery_attempt_from_payment_attempt, recovery_intent_from_payment_attempt) =
        payment_attempt_with_recovery_intent;

    // When intent_retry_count is strictly less than threshold, billing connector didnt complete its configured retry attempts
    (intent_retry_count < mca_retry_threshold)
        .then(|| {
            logger::info!(
                "Payment retry count {} is less than threshold {}, waiting for billing connector",
                intent_retry_count,
                mca_retry_threshold
            );
            Ok(webhooks::WebhookResponseTracker::NoEffect)
        })
        .async_unwrap_or_else(|| async {
            // Call calculate_job
            core::revenue_recovery::upsert_calculate_pcr_task(
                billing_connector_account,
                state,
                platform,
                recovery_intent_from_payment_attempt,
                business_profile,
                intent_retry_count,
                recovery_attempt_from_payment_attempt
                    .as_ref()
                    .map(|attempt| attempt.attempt_id.clone()),
                recovery_attempt_from_payment_attempt
                    .as_ref()
                    .and_then(|attempt| attempt.standardised_error_code),
                storage::ProcessTrackerRunner::PassiveRecoveryWorkflow,
                revenue_recovery_retry,
            )
            .await
        })
        .await
}

#[derive(Debug)]
pub struct RevenueRecoveryInvoice(revenue_recovery::RevenueRecoveryInvoiceData);

/// The attempts of an invoice, as the transaction of a recovery request sees them.
#[cfg(feature = "v2")]
pub struct RecoveryRequestAttempts {
    /// The attempt that recorded the transaction, once it is recorded.
    pub recorded: Option<revenue_recovery::RecoveryPaymentAttempt>,
    /// How many attempts were recorded on the invoice before the transaction's.
    pub earlier: usize,
    /// The card of the last merchant-initiated attempt recorded before the transaction's: the card
    /// the invoice's last decision, and its error code, were for.
    pub previous_retry_card: Option<String>,
    /// How many of the invoice's attempts count as retries.
    pub counted_as_retries: usize,
}
#[derive(Debug)]
pub struct RevenueRecoveryAttempt(revenue_recovery::RevenueRecoveryAttemptData);

/// Whether the merchant initiated an attempt, by what it was recorded with.
#[cfg(feature = "v2")]
fn is_merchant_initiated_attempt(attempt: &api_payments::PaymentAttemptResponse) -> bool {
    attempt
        .feature_metadata
        .as_ref()
        .and_then(|feature_metadata| feature_metadata.revenue_recovery.as_ref())
        .is_none_or(|recovery_data| {
            revenue_recovery::is_merchant_initiated(
                recovery_data.customer_present,
                recovery_data.setup_future_usage,
            )
        })
}

/// How many of an invoice's attempts count as retries, replayed in the order they were made: every
/// merchant-initiated one, and a customer-initiated one on the invoice's card at the time. The first
/// attempt's card is the invoice's until a merchant-initiated attempt brings its own.
#[cfg(feature = "v2")]
fn count_retries(attempts: &[api_payments::PaymentAttemptResponse]) -> usize {
    let mut attempts: Vec<&api_payments::PaymentAttemptResponse> = attempts.iter().collect();
    attempts.sort_by_key(|attempt| attempt.created_at);
    let mut invoice_card: Option<&String> = None;
    let mut retries: usize = 0;
    for attempt in attempts {
        let card = attempt.payment_token.as_ref();
        let is_merchant_initiated = is_merchant_initiated_attempt(attempt);
        if is_merchant_initiated || invoice_card.is_none() || card == invoice_card {
            retries += 1;
        }
        if card.is_some() && (is_merchant_initiated || invoice_card.is_none()) {
            invoice_card = card;
        }
    }
    retries.saturating_sub(1)
}

/// Why a customer attempt is not counted
#[derive(Debug)]
enum CustomerAttemptNotCounted {
    /// No card on the attempt
    NoCard,
    /// The invoice has no billing start yet
    NoBillingStart,
    /// Not the invoice's card
    OtherCard,
    /// After the invoice's grace window
    AfterGraceWindow {
        billing_started_at: time::PrimitiveDateTime,
        grace_period_days: u16,
    },
    /// No MIT failure on the card before the attempt
    NoFailureBefore,
}

impl CustomerAttemptNotCounted {
    fn as_str(&self) -> &'static str {
        match self {
            Self::NoCard => "no_card",
            Self::NoBillingStart => "no_billing_start",
            Self::OtherCard => "other_card",
            Self::AfterGraceWindow { .. } => "after_grace_window",
            Self::NoFailureBefore => "no_failure_before",
        }
    }
}

/// Whether `made_at` is before `billing_started_at` plus `grace_period_days`.
fn is_within_grace_window(
    made_at: time::PrimitiveDateTime,
    billing_started_at: time::PrimitiveDateTime,
    grace_period_days: u16,
) -> bool {
    billing_started_at
        .checked_add(time::Duration::days(i64::from(grace_period_days)))
        .is_some_and(|grace_window_end| made_at < grace_window_end)
}

impl RevenueRecoveryInvoice {
    pub async fn get_or_create_custom_recovery_intent(
        data: api_models::payments::RecoveryPaymentsCreate,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
    ) -> CustomResult<revenue_recovery::RecoveryPaymentIntent, errors::RevenueRecoveryError> {
        let recovery_intent = Self(revenue_recovery::RevenueRecoveryInvoiceData::foreign_from(
            data,
        ));
        recovery_intent
            .get_payment_intent(state, req_state, platform, profile)
            .await
            .transpose()
            .async_unwrap_or_else(|| async {
                recovery_intent
                    .create_payment_intent(state, req_state, platform, profile)
                    .await
            })
            .await
    }

    /// The invoice of a transaction the merchant reported, when Hyperswitch already has it.
    pub async fn find_custom_recovery_intent(
        data: api_models::payments::RecoveryPaymentsCreate,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
    ) -> CustomResult<Option<revenue_recovery::RecoveryPaymentIntent>, errors::RevenueRecoveryError>
    {
        Self(revenue_recovery::RevenueRecoveryInvoiceData::foreign_from(
            data,
        ))
        .get_payment_intent(state, req_state, platform, profile)
        .await
    }

    /// Fills in partial authorization from the billing connector account when the invoice
    /// itself does not carry a value.
    fn with_default_partial_authorization(mut self, default: bool) -> Self {
        self.0.enable_partial_authorization = self
            .0
            .enable_partial_authorization
            .or_else(|| Some(default.into()));
        self
    }

    fn get_recovery_invoice_details(
        connector_enum: &connector_integration_interface::ConnectorEnum,
        request_details: &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
        billing_connector_invoice_details: Option<
            &revenue_recovery_response::BillingConnectorInvoiceSyncResponse,
        >,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        billing_connector_invoice_details.map_or_else(
            || {
                interface_webhooks::IncomingWebhook::get_revenue_recovery_invoice_details(
                    connector_enum,
                    request_details,
                )
                .change_context(errors::RevenueRecoveryError::InvoiceWebhookProcessingFailed)
                .attach_printable("Failed while getting revenue recovery invoice details")
                .map(RevenueRecoveryInvoice)
            },
            |data| {
                Ok(Self(revenue_recovery::RevenueRecoveryInvoiceData::from(
                    data,
                )))
            },
        )
    }

    async fn get_payment_intent(
        &self,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
    ) -> CustomResult<Option<revenue_recovery::RecoveryPaymentIntent>, errors::RevenueRecoveryError>
    {
        let payment_response = Box::pin(payments::payments_get_intent_using_merchant_reference(
            state.clone(),
            platform.clone(),
            profile.clone(),
            req_state.clone(),
            &self.0.merchant_reference_id,
            hyperswitch_domain_models::payments::HeaderPayload::default(),
        ))
        .await;
        let response = match payment_response {
            Ok(services::ApplicationResponse::JsonWithHeaders((payments_response, _))) => {
                let payment_id = payments_response.id.clone();
                let status = payments_response.status;
                let feature_metadata = payments_response.feature_metadata;
                let merchant_id = platform.get_processor().get_account().get_id().clone();
                let revenue_recovery_invoice_data = &self.0;
                Ok(Some(revenue_recovery::RecoveryPaymentIntent {
                    payment_id,
                    status,
                    feature_metadata,
                    merchant_id,
                    merchant_reference_id: Some(
                        revenue_recovery_invoice_data.merchant_reference_id.clone(),
                    ),
                    invoice_amount: revenue_recovery_invoice_data.amount,
                    invoice_currency: revenue_recovery_invoice_data.currency,
                    created_at: revenue_recovery_invoice_data.billing_started_at,
                    billing_address: revenue_recovery_invoice_data.billing_address.clone(),
                }))
            }
            Err(err)
                if matches!(
                    err.current_context(),
                    &errors::ApiErrorResponse::PaymentNotFound
                ) =>
            {
                Ok(None)
            }
            Ok(_) => Err(errors::RevenueRecoveryError::PaymentIntentFetchFailed)
                .attach_printable("Unexpected response from payment intent core"),
            error @ Err(_) => {
                logger::error!(?error);
                Err(errors::RevenueRecoveryError::PaymentIntentFetchFailed)
                    .attach_printable("failed to fetch payment intent recovery webhook flow")
            }
        }?;
        Ok(response)
    }
    async fn create_payment_intent(
        &self,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
    ) -> CustomResult<revenue_recovery::RecoveryPaymentIntent, errors::RevenueRecoveryError> {
        let payload = api_payments::PaymentsCreateIntentRequest::from(&self.0);
        let global_payment_id = id_type::GlobalPaymentId::generate(&state.conf.cell_information.id);

        let create_intent_response = Box::pin(payments::payments_intent_core::<
            router_flow_types::payments::PaymentCreateIntent,
            api_payments::PaymentsIntentResponse,
            _,
            _,
            hyperswitch_domain_models::payments::PaymentIntentData<
                router_flow_types::payments::PaymentCreateIntent,
            >,
        >(
            state.clone(),
            req_state.clone(),
            platform.clone(),
            profile.clone(),
            payments::operations::PaymentIntentCreate,
            payload,
            global_payment_id,
            hyperswitch_domain_models::payments::HeaderPayload::default(),
        ))
        .await
        .change_context(errors::RevenueRecoveryError::PaymentIntentCreateFailed)?;

        let response = create_intent_response
            .get_json_body()
            .change_context(errors::RevenueRecoveryError::PaymentIntentCreateFailed)
            .attach_printable("expected json response")?;

        let merchant_id = platform.get_processor().get_account().get_id().clone();
        let revenue_recovery_invoice_data = &self.0;

        Ok(revenue_recovery::RecoveryPaymentIntent {
            payment_id: response.id,
            status: response.status,
            feature_metadata: response.feature_metadata,
            merchant_id,
            merchant_reference_id: Some(
                revenue_recovery_invoice_data.merchant_reference_id.clone(),
            ),
            invoice_amount: revenue_recovery_invoice_data.amount,
            invoice_currency: revenue_recovery_invoice_data.currency,
            created_at: revenue_recovery_invoice_data.billing_started_at,
            billing_address: revenue_recovery_invoice_data.billing_address.clone(),
        })
    }
}

impl RevenueRecoveryAttempt {
    #[allow(clippy::too_many_arguments)]
    pub async fn load_recovery_attempt_from_api(
        data: &api_models::payments::RecoveryPaymentsCreate,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
        connector_details: &common_types::payments::RecoveryConnectorDetails,
        grace_period_days: u16,
    ) -> CustomResult<
        (
            revenue_recovery::RecoveryPaymentAttempt,
            revenue_recovery::RecoveryPaymentIntent,
        ),
        errors::RevenueRecoveryError,
    > {
        let recovery_attempt = Self(revenue_recovery::RevenueRecoveryAttemptData::foreign_from(
            data,
        ));
        // A transaction can be reported only once for an invoice, so one that is already
        // recorded is rejected instead of being recorded again.
        let existing_attempt = recovery_attempt
            .get_payment_attempt(state, req_state, platform, profile, payment_intent)
            .await?;
        if existing_attempt.is_some() {
            return Err(report!(
                errors::RevenueRecoveryError::PaymentAttemptAlreadyRecorded
            ));
        }
        recovery_attempt
            .record_payment_attempt(
                state,
                req_state,
                platform,
                profile,
                payment_intent,
                connector_details,
                grace_period_days,
                data.customer_present,
                data.setup_future_usage,
                None,
            )
            .await
    }

    /// What the attempts of the invoice say about the transaction of a recovery request: the
    /// attempt that recorded it, if any, so the caller can tell whether this request recorded it on
    /// an earlier run or another request did, and the attempts recorded before it.
    pub async fn find_recovery_request_attempt(
        data: &api_models::payments::RecoveryPaymentsCreate,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
    ) -> CustomResult<RecoveryRequestAttempts, errors::RevenueRecoveryError> {
        let recovery_attempt = Self(revenue_recovery::RevenueRecoveryAttemptData::foreign_from(
            data,
        ));
        let attempts =
            Self::list_attempts(state, req_state, platform, profile, payment_intent).await?;
        let listed = recovery_attempt.find_listed_attempt(&attempts);
        let recorded_at = listed.as_ref().map(|attempt| attempt.created_at);
        let earlier: Vec<&api_payments::PaymentAttemptResponse> = attempts
            .payment_attempt_list
            .iter()
            .filter(|attempt| {
                recorded_at.is_none_or(|recorded_at| attempt.created_at < recorded_at)
            })
            .collect();
        let previous_retry_card = earlier
            .iter()
            .filter(|attempt| is_merchant_initiated_attempt(attempt))
            .max_by_key(|attempt| attempt.created_at)
            .and_then(|attempt| attempt.payment_token.clone());
        let counted_as_retries = count_retries(&attempts.payment_attempt_list);
        let recorded = match listed {
            Some(attempt) => Some(recovery_attempt.to_recovery_attempt(state, attempt).await),
            None => None,
        };
        Ok(RecoveryRequestAttempts {
            recorded,
            earlier: earlier.len(),
            previous_retry_card,
            counted_as_retries,
        })
    }

    /// Records the transaction of a recovery request, with the request's id on the attempt.
    /// The caller has checked under the invoice's lock that it is not recorded yet. Returns the
    /// recorded attempt and the invoice's payment intent as the record left it.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_recovery_request_attempt(
        data: &api_models::payments::RecoveryPaymentsCreate,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
        connector_details: &common_types::payments::RecoveryConnectorDetails,
        grace_period_days: u16,
        recovery_request_id: String,
    ) -> CustomResult<
        (
            revenue_recovery::RecoveryPaymentAttempt,
            domain_payments::PaymentIntent,
        ),
        errors::RevenueRecoveryError,
    > {
        let ((recorded_attempt, _), recorded_payment_intent) = Box::pin(
            Self(revenue_recovery::RevenueRecoveryAttemptData::foreign_from(
                data,
            ))
            .record_payment_attempt_and_get_intent(
                state,
                req_state,
                platform,
                profile,
                payment_intent,
                connector_details,
                grace_period_days,
                data.customer_present,
                data.setup_future_usage,
                Some(recovery_request_id),
            ),
        )
        .await?;
        Ok((recorded_attempt, recorded_payment_intent))
    }

    fn get_recovery_invoice_transaction_details(
        connector_enum: &connector_integration_interface::ConnectorEnum,
        request_details: &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
        billing_connector_payment_details: Option<
            &revenue_recovery_response::BillingConnectorPaymentsSyncResponse,
        >,
        billing_connector_invoice_details: &revenue_recovery::RevenueRecoveryInvoiceData,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        billing_connector_payment_details.map_or_else(
            || {
                interface_webhooks::IncomingWebhook::get_revenue_recovery_attempt_details(
                    connector_enum,
                    request_details,
                )
                .change_context(errors::RevenueRecoveryError::TransactionWebhookProcessingFailed)
                .attach_printable(
                    "Failed to get recovery attempt details from the billing connector",
                )
                .map(RevenueRecoveryAttempt)
            },
            |data| {
                Ok(Self(revenue_recovery::RevenueRecoveryAttemptData::from((
                    data,
                    billing_connector_invoice_details,
                ))))
            },
        )
    }
    /// Billing connectors send the card bin but not the issuer level details of the card, those
    /// have to be looked up locally from the `card_info` table using the bin. This enriches the
    /// attempt's card info in place, so that every consumer built from it, the payment attempt,
    /// the payment intent's feature metadata and the payment processor token in redis, sees the
    /// same enriched data. Details already sent by the billing connector are left untouched, and
    /// a webhook without a bin is left as is instead of being failed.
    async fn enrich_card_info_using_card_bin(&mut self, state: &SessionState) {
        let card_bin_info = self
            .0
            .card_info
            .card_isin
            .clone()
            .async_and_then(|card_isin| async move {
                state
                    .store
                    .get_card_info(card_isin.as_str())
                    .await
                    .map_err(|error| services::logger::warn!(card_info_error=?error))
                    .ok()
            })
            .await
            .flatten();

        if let Some(card_bin_info) = card_bin_info {
            let card_info = &mut self.0.card_info;
            card_info.card_issuer = card_info.card_issuer.take().or(card_bin_info.card_issuer);
            card_info.card_network = card_info.card_network.take().or(card_bin_info.card_network);
            card_info.card_type = card_info.card_type.take().or(card_bin_info.card_type);
            card_info.card_issuing_country = card_info
                .card_issuing_country
                .take()
                .or(card_bin_info.card_issuing_country);
            card_info.card_issuing_country_code = card_info
                .card_issuing_country_code
                .take()
                .or(card_bin_info.country_code);
            card_info.bank_code = card_info.bank_code.take().or(card_bin_info.bank_code);
        }
    }

    pub fn get_revenue_recovery_attempt(
        payment_intent: &domain_payments::PaymentIntent,
        revenue_recovery_metadata: &api_payments::PaymentRevenueRecoveryMetadata,
        billing_connector_account: &domain::MerchantConnectorAccount,
        card_info: api_payments::AdditionalCardInfo,
        payment_processor_token: &str,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        let revenue_recovery_data = payment_intent
            .create_revenue_recovery_attempt_data(
                revenue_recovery_metadata.clone(),
                billing_connector_account,
                card_info,
                payment_processor_token,
            )
            .change_context(errors::RevenueRecoveryError::RevenueRecoveryAttemptDataCreateFailed)
            .attach_printable("Failed to build recovery attempt data")?;
        Ok(Self(revenue_recovery_data))
    }
    async fn get_payment_attempt(
        &self,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
    ) -> CustomResult<
        Option<(
            revenue_recovery::RecoveryPaymentAttempt,
            revenue_recovery::RecoveryPaymentIntent,
        )>,
        errors::RevenueRecoveryError,
    > {
        let attempts =
            Self::list_attempts(state, req_state, platform, profile, payment_intent).await?;
        let payment_attempt = match self.find_listed_attempt(&attempts) {
            Some(attempt) => Some(self.to_recovery_attempt(state, attempt).await),
            None => None,
        };
        // If we have an attempt, combine it with payment_intent in a tuple.
        Ok(payment_attempt.map(|attempt| (attempt, (*payment_intent).clone())))
    }

    /// The attempts of the invoice, through the list attempts operation.
    async fn list_attempts(
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
    ) -> CustomResult<api_payments::PaymentAttemptListResponse, errors::RevenueRecoveryError> {
        let attempt_response =
            Box::pin(payments::payments_list_attempts_using_payment_intent_id::<
                payments::operations::PaymentGetListAttempts,
                api_payments::PaymentAttemptListResponse,
                _,
                payments::operations::payment_attempt_list::PaymentGetListAttempts,
                hyperswitch_domain_models::payments::PaymentAttemptListData<
                    payments::operations::PaymentGetListAttempts,
                >,
            >(
                state.clone(),
                req_state.clone(),
                platform.clone(),
                profile.clone(),
                payments::operations::PaymentGetListAttempts,
                api_payments::PaymentAttemptListRequest {
                    payment_intent_id: payment_intent.payment_id.clone(),
                },
                payment_intent.payment_id.clone(),
                hyperswitch_domain_models::payments::HeaderPayload::default(),
            ))
            .await;
        match attempt_response {
            Ok(services::ApplicationResponse::JsonWithHeaders((payments_response, _))) => {
                Ok(payments_response)
            }
            Ok(_) => Err(errors::RevenueRecoveryError::PaymentAttemptFetchFailed)
                .attach_printable("Unexpected response from payment intent core"),
            error @ Err(_) => {
                logger::error!(?error);
                Err(errors::RevenueRecoveryError::PaymentAttemptFetchFailed)
                    .attach_printable("failed to fetch payment attempt in recovery webhook flow")
            }
        }
    }

    /// This transaction's attempt among the invoice's attempts, found by its charge id when it has
    /// one, and otherwise by its connector transaction id.
    fn find_listed_attempt(
        &self,
        attempts: &api_payments::PaymentAttemptListResponse,
    ) -> Option<api_payments::PaymentAttemptResponse> {
        self.0
            .charge_id
            .as_ref()
            .map(|charge_id| {
                attempts.find_attempt_in_attempts_list_using_charge_id(charge_id.clone())
            })
            .unwrap_or_else(|| {
                self.0
                    .connector_transaction_id
                    .as_ref()
                    .and_then(|transaction_id| {
                        attempts.find_attempt_in_attempts_list_using_connector_transaction_id(
                            transaction_id,
                        )
                    })
            })
    }

    /// The attempt as revenue recovery reads it, with its standardised error code.
    async fn to_recovery_attempt(
        &self,
        state: &SessionState,
        res: api_payments::PaymentAttemptResponse,
    ) -> revenue_recovery::RecoveryPaymentAttempt {
        let standardised_error_code = retry_stats::events::resolve_standardised_error_code(
            state,
            res.connector.clone(),
            res.error.as_ref().map(|e| e.code.clone()),
            res.error.as_ref().map(|e| e.message.clone()),
            res.error
                .as_ref()
                .and_then(|e| e.network_decline_code.clone()),
            self.0.card_info.card_network.clone(),
        )
        .await;
        revenue_recovery::RecoveryPaymentAttempt {
            attempt_id: res.id.to_owned(),
            attempt_status: res.status.to_owned(),
            feature_metadata: res.feature_metadata.to_owned(),
            amount: res.amount.net_amount,
            network_advice_code: res.error.clone().and_then(|e| e.network_advice_code), // Placeholder, to be populated if available
            network_decline_code: res.error.clone().and_then(|e| e.network_decline_code), // Placeholder, to be populated if available
            error_code: res.error.clone().map(|error| error.code),
            created_at: res.created_at,
            standardised_error_code,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_payment_attempt(
        &self,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
        connector_details: &common_types::payments::RecoveryConnectorDetails,
        grace_period_days: u16,
        customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,
        setup_future_usage: Option<common_enums::FutureUsage>,
        recovery_request_id: Option<String>,
    ) -> CustomResult<
        (
            revenue_recovery::RecoveryPaymentAttempt,
            revenue_recovery::RecoveryPaymentIntent,
        ),
        errors::RevenueRecoveryError,
    > {
        Box::pin(self.record_payment_attempt_and_get_intent(
            state,
            req_state,
            platform,
            profile,
            payment_intent,
            connector_details,
            grace_period_days,
            customer_present,
            setup_future_usage,
            recovery_request_id,
        ))
        .await
        .map(|(recorded, _)| recorded)
    }

    /// Records the transaction like [`Self::record_payment_attempt`], and also returns the
    /// invoice's payment intent as the record left it.
    #[allow(clippy::too_many_arguments)]
    async fn record_payment_attempt_and_get_intent(
        &self,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
        connector_details: &common_types::payments::RecoveryConnectorDetails,
        grace_period_days: u16,
        customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,
        setup_future_usage: Option<common_enums::FutureUsage>,
        recovery_request_id: Option<String>,
    ) -> CustomResult<
        (
            (
                revenue_recovery::RecoveryPaymentAttempt,
                revenue_recovery::RecoveryPaymentIntent,
            ),
            domain_payments::PaymentIntent,
        ),
        errors::RevenueRecoveryError,
    > {
        // One GSM row gives both the error's standardised code and whether the card is hard
        // declined.
        let gsm_record = self
            .get_recovery_gsm_record(state, connector_details.get_connector())
            .await;
        let request_payload: api_payments::PaymentsAttemptRecordRequest = self
            .create_payment_record_request(
                state,
                connector_details,
                common_enums::TriggeredBy::External,
                customer_present,
                setup_future_usage,
                recovery_request_id,
                gsm_record.as_ref(),
            )
            .await?;
        // The response carries back the error the request was built with.
        let standardised_error_code = request_payload.standardised_error_code;
        let attempt_response = Box::pin(payments::record_attempt_and_get_intent(
            state.clone(),
            req_state.clone(),
            platform.clone(),
            profile.clone(),
            request_payload,
            payment_intent.payment_id.clone(),
            hyperswitch_domain_models::payments::HeaderPayload::default(),
        ))
        .await;

        let (recovery_attempt, updated_recovery_intent, recorded_payment_intent) =
            match attempt_response {
                Ok((
                    services::ApplicationResponse::JsonWithHeaders((attempt_response, _)),
                    recorded_payment_intent,
                )) => {
                    Ok((
                        revenue_recovery::RecoveryPaymentAttempt {
                            attempt_id: attempt_response.id.clone(),
                            attempt_status: attempt_response.status,
                            feature_metadata: attempt_response.payment_attempt_feature_metadata,
                            amount: attempt_response.amount,
                            network_advice_code: attempt_response
                                .error_details
                                .clone()
                                .and_then(|error| error.network_decline_code), // Placeholder, to be populated if available
                            network_decline_code: attempt_response
                                .error_details
                                .clone()
                                .and_then(|error| error.network_decline_code), // Placeholder, to be populated if available
                            error_code: attempt_response
                                .error_details
                                .clone()
                                .map(|error| error.code),
                            created_at: attempt_response.created_at,
                            standardised_error_code,
                        },
                        revenue_recovery::RecoveryPaymentIntent {
                            payment_id: payment_intent.payment_id.clone(),
                            status: attempt_response.status.into(), // Using status from attempt_response
                            feature_metadata: attempt_response.payment_intent_feature_metadata, // Using feature_metadata from attempt_response
                            merchant_id: payment_intent.merchant_id.clone(),
                            merchant_reference_id: payment_intent.merchant_reference_id.clone(),
                            invoice_amount: payment_intent.invoice_amount,
                            invoice_currency: payment_intent.invoice_currency,
                            created_at: payment_intent.created_at,
                            billing_address: payment_intent.billing_address.clone(),
                        },
                        recorded_payment_intent,
                    ))
                }
                Ok(_) => Err(errors::RevenueRecoveryError::PaymentAttemptFetchFailed)
                    .attach_printable("Unexpected response from record attempt core"),
                Err(error) => {
                    logger::error!(?error);
                    // Retrying cannot record another attempt after the invoice reaches a final state.
                    let recovery_error = match error.current_context() {
                        errors::ApiErrorResponse::PaymentUnexpectedState {
                            current_value, ..
                        } => errors::RevenueRecoveryError::PaymentAttemptRecordNotAllowed {
                            status: current_value.clone(),
                        },
                        _ => errors::RevenueRecoveryError::PaymentAttemptFetchFailed,
                    };
                    Err(recovery_error)
                        .attach_printable("failed to record attempt in recovery webhook flow")
                }
            }?;

        // Only merchant retries count: MIT transactions after the invoice's first one (which comes
        // before its recovery metadata is set). Reported ones must also be on the invoice's card.
        let invoice_recovery_metadata = payment_intent
            .feature_metadata
            .as_ref()
            .and_then(|feature_metadata| feature_metadata.revenue_recovery.as_ref());
        let is_merchant_initiated =
            revenue_recovery::is_merchant_initiated(customer_present, setup_future_usage);
        let is_merchant_retry = invoice_recovery_metadata.is_some() && is_merchant_initiated;
        let invoice_card = invoice_recovery_metadata.map(|recovery_metadata| {
            &recovery_metadata
                .billing_connector_payment_details
                .payment_processor_token
        });
        let is_on_invoice_card = !matches!(
            connector_details,
            common_types::payments::RecoveryConnectorDetails::ReportedByMerchant { .. }
        ) || invoice_card
            .is_none_or(|card| self.0.processor_payment_method_token.as_ref() == Some(card));

        let card_last_mit_failure = RedisTokenManager::get_last_mit_failure(
            state,
            &self.0.connector_customer_id,
            self.0.processor_payment_method_token.as_deref(),
        )
        .await;

        let mit_failure_before_customer_payment =
            if recovery_attempt.is_terminal() && !is_merchant_initiated {
                self.validate_customer_attempt(
                    invoice_recovery_metadata,
                    grace_period_days,
                    card_last_mit_failure,
                    recovery_attempt.created_at,
                )
                .inspect_err(|reason| {
                    logger::info!(?reason, "customer attempt not counted");
                    crate::routes::metrics::REVENUE_RECOVERY_CUSTOMER_ATTEMPT_NOT_COUNTED.add(
                        1,
                        router_env::metric_attributes!(("reason", reason.as_str())),
                    );
                })
                .ok()
            } else {
                None
            };
        let is_paid_in_full = recovery_attempt.is_paid_in_full();
        let customer_payments = mit_failure_before_customer_payment
            .filter(|_| is_paid_in_full)
            .and_then(|failure| {
                let customer_payments = CustomerPaymentRecord::for_customer_payment(
                    recovery_attempt.created_at,
                    failure.transaction_at,
                );
                if customer_payments.is_none() {
                    logger::info!(
                        "card customer payments not updated: the payment came within 24 \
                             hours of the failure, or 360 hours or more after it"
                    );
                }
                customer_payments
            });

        let stored_in_redis = self
            .store_payment_processor_tokens_in_redis(
                state,
                &recovery_attempt,
                gsm_record.as_ref(),
                customer_payments,
                is_merchant_initiated,
            )
            .await;

        // Recorded after the card is stored, as its issuer and funding type are read from there.
        if recovery_attempt.is_terminal() && is_merchant_retry && is_on_invoice_card {
            let previous_mit_failure = retry_stats::events::mit_failure_before(
                card_last_mit_failure,
                recovery_attempt.created_at,
            );
            let cluster_key = retry_stats::events::get_cluster_key_for_card(
                state,
                previous_mit_failure.and_then(|failure| failure.standardised_error_code),
                recorded_payment_intent.get_billing_country(),
                recorded_payment_intent
                    .extract_connector_customer_id_from_payment_intent()
                    .ok()
                    .as_deref(),
                self.0.processor_payment_method_token.as_deref(),
            )
            .await;
            retry_stats::RetryOutcomeEvent::from_retry_outcome(
                recovery_attempt.created_at,
                cluster_key,
                previous_mit_failure,
                recovery_attempt.is_charged(),
            )
            .record(state)
            .await;
        }

        if let Some(previous_mit_failure) = mit_failure_before_customer_payment {
            let cluster_key = retry_stats::events::get_cluster_key_for_card(
                state,
                previous_mit_failure.standardised_error_code,
                recorded_payment_intent.get_billing_country(),
                recorded_payment_intent
                    .extract_connector_customer_id_from_payment_intent()
                    .ok()
                    .as_deref(),
                self.0.processor_payment_method_token.as_deref(),
            )
            .await;
            match retry_stats::RetryOutcomeEvent::from_customer_attempt(
                cluster_key,
                previous_mit_failure,
                recovery_attempt.created_at,
                is_paid_in_full,
            ) {
                Some(event) => event.record(state).await,
                None => logger::info!(
                    "customer attempt not counted: made 360 hours or more after the failure"
                ),
            }
        }
        if let Err(error) = stored_in_redis {
            router_env::logger::error!(
                "Failed to store payment processor tokens in Redis: {:?}",
                error
            );
            // A transaction the merchant reports is recorded by now, and reporting it again would
            // be refused as a duplicate, so they still get an answer.
            if connector_details.has_connector_accounts() {
                return Err(errors::RevenueRecoveryError::RevenueRecoveryRedisInsertFailed.into());
            }
        }

        Ok((
            (recovery_attempt, updated_recovery_intent),
            recorded_payment_intent,
        ))
    }

    /// The revenue recovery GSM row of the transaction's error, which gives both whether the
    /// card is hard declined and the error's standardised code. A transaction without an error
    /// code has none.
    pub(crate) async fn get_recovery_gsm_record(
        &self,
        state: &SessionState,
        connector: String,
    ) -> Option<GatewayStatusMap> {
        let attempt_data = &self.0;
        let error_code = attempt_data.error_code.clone()?;
        helpers::get_gsm_record(
            state,
            connector,
            REVENUE_RECOVERY,
            consts::DEFAULT_SUBFLOW_STR,
            Some(error_code),
            attempt_data.error_message.clone(),
            attempt_data.network_decline_code.clone(),
            attempt_data.card_info.card_network.clone(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_payment_record_request(
        &self,
        state: &SessionState,
        connector_details: &common_types::payments::RecoveryConnectorDetails,
        triggered_by: common_enums::TriggeredBy,
        customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,
        setup_future_usage: Option<common_enums::FutureUsage>,
        recovery_request_id: Option<String>,
        gsm_record: Option<&GatewayStatusMap>,
    ) -> CustomResult<api_payments::PaymentsAttemptRecordRequest, errors::RevenueRecoveryError>
    {
        let revenue_recovery_attempt_data = &self.0;
        let amount_details =
            api_payments::PaymentAttemptAmountDetails::from(revenue_recovery_attempt_data);
        let feature_metadata = api_payments::PaymentAttemptFeatureMetadata {
            revenue_recovery: Some(api_payments::PaymentAttemptRevenueRecoveryData {
                // Since we are recording the external paymenmt attempt, this is hardcoded to External
                attempt_triggered_by: triggered_by,
                charge_id: self.0.charge_id.clone(),
                customer_present,
                setup_future_usage,
                recovery_request_id,
            }),
        };

        let card_info = revenue_recovery_attempt_data
            .card_info
            .card_isin
            .clone()
            .async_and_then(|isin| async move {
                let issuer_identifier_number = isin.clone();
                state
                    .store
                    .get_card_info(issuer_identifier_number.as_str())
                    .await
                    .map_err(|error| services::logger::warn!(card_info_error=?error))
                    .ok()
            })
            .await
            .flatten();
        let payment_method_data = api_models::payments::RecordAttemptPaymentMethodDataRequest {
            payment_method_data: api_models::payments::AdditionalPaymentData::Card(Box::new(
                revenue_recovery_attempt_data.card_info.clone(),
            )),
            billing: None,
        };

        let card_issuer = revenue_recovery_attempt_data.card_info.card_issuer.clone();

        let error =
            Option::<api_payments::RecordAttemptErrorDetails>::from(revenue_recovery_attempt_data);

        let standardised_error_code = match revenue_recovery_attempt_data.status {
            common_enums::AttemptStatus::Charged | common_enums::AttemptStatus::PartialCharged => {
                None
            }
            _ => revenue_recovery_attempt_data
                .error_code
                .as_deref()
                .and_then(|error_code| {
                    retry_stats::events::get_standardised_code(gsm_record, error_code)
                }),
        };

        Ok(api_payments::PaymentsAttemptRecordRequest {
            amount_details,
            status: revenue_recovery_attempt_data.status,
            billing: None,
            shipping: None,
            connector_details: connector_details.clone(),
            error,
            description: None,
            connector_transaction_id: revenue_recovery_attempt_data
                .connector_transaction_id
                .clone(),
            payment_method_type: revenue_recovery_attempt_data.payment_method_type,
            payment_method_subtype: revenue_recovery_attempt_data.payment_method_sub_type,
            payment_method_data: revenue_recovery_attempt_data
                .processor_payment_method_token
                .is_some()
                .then_some(payment_method_data),
            metadata: None,
            feature_metadata: Some(feature_metadata),
            transaction_created_at: revenue_recovery_attempt_data.transaction_created_at,
            processor_payment_method_token: revenue_recovery_attempt_data
                .processor_payment_method_token
                .clone(),
            connector_customer_id: revenue_recovery_attempt_data.connector_customer_id.clone(),
            retry_count: revenue_recovery_attempt_data.retry_count,
            invoice_next_billing_time: revenue_recovery_attempt_data.invoice_next_billing_time,
            invoice_billing_started_at_time: revenue_recovery_attempt_data
                .invoice_billing_started_at_time,
            triggered_by,
            card_network: revenue_recovery_attempt_data.card_info.card_network.clone(),
            card_issuer,
            standardised_error_code,
        })
    }

    pub async fn find_payment_merchant_connector_account(
        &self,
        state: &SessionState,
        key_store: &domain::MerchantKeyStore,
        billing_connector_account: &domain::MerchantConnectorAccount,
    ) -> CustomResult<domain::MerchantConnectorAccount, errors::RevenueRecoveryError> {
        let connector_account_reference_id = &self.0.connector_account_reference_id;

        let payment_merchant_connector_account_id = billing_connector_account
            .get_payment_merchant_connector_account_id_using_account_reference_id(
                connector_account_reference_id.clone(),
            )
            .ok_or(report!(
                errors::RevenueRecoveryError::PaymentMerchantConnectorAccountNotFound {
                    id: connector_account_reference_id.clone()
                }
            ))
            .attach_printable_lazy(|| {
                format!(
                    "no payment merchant connector account is mapped to account reference id \
                     {connector_account_reference_id} in the feature metadata of billing connector \
                     account {}",
                    billing_connector_account.get_id().get_string_repr()
                )
            })?;

        state
            .accounts_store
            .find_merchant_connector_account_by_id(
                &payment_merchant_connector_account_id,
                key_store,
            )
            .await
            .change_context(
                errors::RevenueRecoveryError::PaymentMerchantConnectorAccountNotFound {
                    id: payment_merchant_connector_account_id
                        .get_string_repr()
                        .to_string(),
                },
            )
            .attach_printable_lazy(|| {
                format!(
                    "failed to fetch payment merchant connector account {} mapped to account \
                     reference id {connector_account_reference_id}",
                    payment_merchant_connector_account_id.get_string_repr()
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    async fn get_recovery_payment_attempt(
        resolved_transaction_details: Option<(Self, domain::MerchantConnectorAccount)>,
        billing_connector_account: &domain::MerchantConnectorAccount,
        grace_period_days: u16,
        state: &SessionState,
        req_state: &ReqState,
        platform: &domain::Platform,
        business_profile: &domain::Profile,
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
    ) -> CustomResult<
        (
            Option<revenue_recovery::RecoveryPaymentAttempt>,
            revenue_recovery::RecoveryPaymentIntent,
        ),
        errors::RevenueRecoveryError,
    > {
        let payment_attempt_with_recovery_intent = match resolved_transaction_details {
            Some((mut invoice_transaction_details, payment_merchant_connector_account)) => {
                // Boxed to keep this future off the enclosing state machine, the recovery webhook
                // chain is deep enough that inlining it can overflow the worker thread's stack.
                Box::pin(invoice_transaction_details.enrich_card_info_using_card_bin(state)).await;

                let (payment_attempt, updated_payment_intent) = invoice_transaction_details
                    .get_payment_attempt(
                        state,
                        req_state,
                        platform,
                        business_profile,
                        payment_intent,
                    )
                    .await
                    .transpose()
                    .async_unwrap_or_else(|| async {
                        invoice_transaction_details
                            .record_payment_attempt(
                                state,
                                req_state,
                                platform,
                                business_profile,
                                payment_intent,
                                &common_types::payments::RecoveryConnectorDetails::ConnectorAccounts(
                                    common_types::payments::RecoveryConnectorAccounts {
                                        billing_connector_id: billing_connector_account.get_id(),
                                        payment_connector_id: payment_merchant_connector_account
                                            .get_id(),
                                        connector: payment_merchant_connector_account
                                            .get_connector_name(),
                                    },
                                ),
                                grace_period_days,
                                None,
                                None,
                                None,
                            )
                            .await
                    })
                    .await?;
                (Some(payment_attempt), updated_payment_intent)
            }

            None => (None, payment_intent.clone()),
        };

        Ok(payment_attempt_with_recovery_intent)
    }

    /// The MIT failure this customer attempt came after, when the attempt is counted.
    fn validate_customer_attempt(
        &self,
        invoice_recovery_metadata: Option<&api_payments::PaymentRevenueRecoveryMetadata>,
        grace_period_days: u16,
        card_last_mit_failure: Option<LastTransactionDetails>,
        made_at: time::PrimitiveDateTime,
    ) -> Result<LastTransactionDetails, CustomerAttemptNotCounted> {
        let card = self
            .0
            .processor_payment_method_token
            .as_deref()
            .ok_or(CustomerAttemptNotCounted::NoCard)?;
        let billing_started_at = invoice_recovery_metadata
            .and_then(|recovery_metadata| recovery_metadata.invoice_billing_started_at_time)
            .ok_or(CustomerAttemptNotCounted::NoBillingStart)?;
        let invoice_card = invoice_recovery_metadata.map(|recovery_metadata| {
            recovery_metadata
                .billing_connector_payment_details
                .payment_processor_token
                .as_str()
        });
        if invoice_card != Some(card) {
            return Err(CustomerAttemptNotCounted::OtherCard);
        }
        if !is_within_grace_window(made_at, billing_started_at, grace_period_days) {
            return Err(CustomerAttemptNotCounted::AfterGraceWindow {
                billing_started_at,
                grace_period_days,
            });
        }
        card_last_mit_failure
            .filter(|failure| failure.transaction_at < made_at)
            .ok_or(CustomerAttemptNotCounted::NoFailureBefore)
    }

    /// Store payment processor tokens in Redis for retry management
    async fn store_payment_processor_tokens_in_redis(
        &self,
        state: &SessionState,
        recovery_attempt: &revenue_recovery::RecoveryPaymentAttempt,
        gsm_record: Option<&GatewayStatusMap>,
        customer_payments: Option<CustomerPaymentRecord>,
        is_merchant_initiated: bool,
    ) -> CustomResult<(), errors::RevenueRecoveryError> {
        let revenue_recovery_attempt_data = &self.0;
        let Some(payment_processor_token) = revenue_recovery_attempt_data
            .processor_payment_method_token
            .clone()
        else {
            return Ok(());
        };

        let error_code = revenue_recovery_attempt_data.error_code.clone();

        let is_hard_decline = gsm_record
            .and_then(|record| record.error_category)
            .map(|category| category == common_enums::ErrorCategory::HardDecline)
            .unwrap_or(false);

        let reference_time = time::PrimitiveDateTime::new(
            recovery_attempt.created_at.date(),
            time::Time::from_hms(recovery_attempt.created_at.hour(), 0, 0)
                .unwrap_or(time::Time::MIDNIGHT),
        );

        // Extract required fields from the revenue recovery attempt data
        let connector_customer_id = revenue_recovery_attempt_data.connector_customer_id.clone();

        // The card's issuer and funding type are taken from the card info table where the bin has
        // a row, over what the transaction carried.
        let card_bin_info = get_card_bin_info(
            state,
            revenue_recovery_attempt_data.card_info.card_isin.as_deref(),
        )
        .await;

        let last_transaction = LastTransactionDetails::for_recorded_attempt(
            recovery_attempt.attempt_status,
            recovery_attempt.created_at,
            recovery_attempt.standardised_error_code,
            error_code.is_some(),
        )
        .filter(|_| is_merchant_initiated);

        if let Some(customer_payments) = &customer_payments {
            logger::info!(
                customer_payments = ?customer_payments.recent_payments,
                "card customer payments: recording a customer payment"
            );
        }

        let attempt_id = recovery_attempt.attempt_id.clone();
        let token_unit = PaymentProcessorTokenStatus {
            error_code,
            inserted_by_attempt_id: attempt_id.clone(),
            daily_retry_history: HashMap::from([(reference_time, 1)]),
            scheduled_at: None,
            is_hard_decline: Some(is_hard_decline),
            modified_at: Some(recovery_attempt.created_at),
            payment_processor_token_details: PaymentProcessorTokenDetails {
                payment_processor_token,
                expiry_month: revenue_recovery_attempt_data
                    .card_info
                    .card_exp_month
                    .clone(),
                expiry_year: revenue_recovery_attempt_data
                    .card_info
                    .card_exp_year
                    .clone(),
                card_issuer: card_bin_info
                    .as_ref()
                    .and_then(|card_bin_info| card_bin_info.card_issuer.clone())
                    .or_else(|| revenue_recovery_attempt_data.card_info.card_issuer.clone()),
                last_four_digits: revenue_recovery_attempt_data.card_info.last4.clone(),
                card_network: revenue_recovery_attempt_data.card_info.card_network.clone(),
                card_type: card_bin_info
                    .as_ref()
                    .and_then(|card_bin_info| card_bin_info.card_type.clone())
                    .or_else(|| revenue_recovery_attempt_data.card_info.card_type.clone()),
                card_isin: revenue_recovery_attempt_data.card_info.card_isin.clone(),
            },
            is_active: Some(true), // Tokens created from recovery attempts are active by default
            account_update_history: None, // No prior account update history exists for freshly ingested tokens
            decision_threshold: None,
            last_transaction_details: None,
            customer_payments,
        };

        // Make the Redis call to store tokens
        RedisTokenManager::upsert_payment_processor_token(
            state,
            &connector_customer_id,
            token_unit,
            last_transaction,
        )
        .await
        .change_context(errors::RevenueRecoveryError::RevenueRecoveryRedisInsertFailed)
        .attach_printable("Failed to store payment processor tokens in Redis")?;

        Ok(())
    }
}

pub struct BillingConnectorPaymentsSyncResponseData(
    revenue_recovery_response::BillingConnectorPaymentsSyncResponse,
);
pub struct BillingConnectorPaymentsSyncFlowRouterData(
    router_types::BillingConnectorPaymentsSyncRouterData,
);

impl BillingConnectorPaymentsSyncResponseData {
    async fn handle_billing_connector_payment_sync_call(
        state: &SessionState,
        platform: &domain::Platform,
        merchant_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        connector_name: &str,
        id: &str,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        let connector_data = api::ConnectorData::get_connector_by_name(
            &state.conf.connectors,
            connector_name,
            api::GetToken::Connector,
            None,
        )
        .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
        .attach_printable("invalid connector name received in payment attempt")?;

        let connector_integration: services::BoxedBillingConnectorPaymentsSyncIntegrationInterface<
            router_flow_types::BillingConnectorPaymentsSync,
            revenue_recovery_request::BillingConnectorPaymentsSyncRequest,
            revenue_recovery_response::BillingConnectorPaymentsSyncResponse,
        > = connector_data.connector.get_connector_integration();

        let router_data =
            BillingConnectorPaymentsSyncFlowRouterData::construct_router_data_for_billing_connector_payment_sync_call(
                state,
                connector_name,
                merchant_connector_account,
                platform,
                id,
            )
            .await
            .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
            .attach_printable(
                "Failed while constructing router data for billing connector psync call",
            )?
            .inner();

        let response = services::execute_connector_processing_step(
            state,
            connector_integration,
            &router_data,
            payments::CallConnectorAction::Trigger,
            None,
            None,
        )
        .await
        .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
        .attach_printable("Failed while fetching billing connector payment details")?;

        let additional_recovery_details = match response.response {
            Ok(response) => Ok(response),
            error @ Err(_) => {
                logger::error!(?error);
                Err(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
                    .attach_printable("Failed while fetching billing connector payment details")
            }
        }?;
        Ok(Self(additional_recovery_details))
    }

    async fn get_billing_connector_payment_details(
        should_billing_connector_payment_api_called: bool,
        state: &SessionState,
        platform: &domain::Platform,
        billing_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        connector_name: &str,
        object_ref_id: &webhooks::ObjectReferenceId,
    ) -> CustomResult<
        Option<revenue_recovery_response::BillingConnectorPaymentsSyncResponse>,
        errors::RevenueRecoveryError,
    > {
        let response_data = match should_billing_connector_payment_api_called {
            true => {
                let billing_connector_transaction_id = object_ref_id
                    .clone()
                    .get_connector_transaction_id_as_string()
                    .change_context(
                        errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed,
                    )
                    .attach_printable("Billing connector Payments api call failed")?;
                let billing_connector_payment_details =
                    Self::handle_billing_connector_payment_sync_call(
                        state,
                        platform,
                        billing_connector_account,
                        connector_name,
                        &billing_connector_transaction_id,
                    )
                    .await?;
                Some(billing_connector_payment_details.inner())
            }
            false => None,
        };

        Ok(response_data)
    }

    fn inner(self) -> revenue_recovery_response::BillingConnectorPaymentsSyncResponse {
        self.0
    }
}

impl BillingConnectorPaymentsSyncFlowRouterData {
    async fn construct_router_data_for_billing_connector_payment_sync_call(
        state: &SessionState,
        connector_name: &str,
        merchant_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        platform: &domain::Platform,
        billing_connector_psync_id: &str,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        let auth_type: types::ConnectorAuthType = helpers::MerchantConnectorAccountType::DbVal(
            Box::new(merchant_connector_account.clone()),
        )
        .get_connector_account_details()
        .parse_value("ConnectorAuthType")
        .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)?;

        let connector = common_enums::connector_enums::Connector::from_str(connector_name)
            .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
            .attach_printable("Cannot find connector from the connector_name")?;

        let connector_params =
            hyperswitch_domain_models::connector_endpoints::Connectors::get_connector_params(
                &state.conf.connectors,
                connector,
            )
            .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
            .attach_printable(format!(
                "cannot find connector params for this connector {connector} in this flow",
            ))?;

        let router_data = types::RouterDataV2 {
            flow: PhantomData::<router_flow_types::BillingConnectorPaymentsSync>,
            tenant_id: state.tenant.tenant_id.clone(),
            resource_common_data: flow_common_types::BillingConnectorPaymentsSyncFlowData,
            connector_auth_type: auth_type,
            request: revenue_recovery_request::BillingConnectorPaymentsSyncRequest {
                connector_params,
                billing_connector_psync_id: billing_connector_psync_id.to_string(),
            },
            response: Err(types::ErrorResponse::default()),
        };

        let old_router_data =
            flow_common_types::BillingConnectorPaymentsSyncFlowData::to_old_router_data(
                router_data,
            )
            .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
            .attach_printable(
                "Cannot construct router data for making the billing connector payments api call",
            )?;

        Ok(Self(old_router_data))
    }

    fn inner(self) -> router_types::BillingConnectorPaymentsSyncRouterData {
        self.0
    }
}

pub struct BillingConnectorInvoiceSyncResponseData(
    revenue_recovery_response::BillingConnectorInvoiceSyncResponse,
);
pub struct BillingConnectorInvoiceSyncFlowRouterData(
    router_types::BillingConnectorInvoiceSyncRouterData,
);

impl BillingConnectorInvoiceSyncResponseData {
    async fn handle_billing_connector_invoice_sync_call(
        state: &SessionState,
        platform: &domain::Platform,
        merchant_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        connector_name: &str,
        id: &str,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        let connector_data = api::ConnectorData::get_connector_by_name(
            &state.conf.connectors,
            connector_name,
            api::GetToken::Connector,
            None,
        )
        .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
        .attach_printable("invalid connector name received in payment attempt")?;

        let connector_integration: services::BoxedBillingConnectorInvoiceSyncIntegrationInterface<
            router_flow_types::BillingConnectorInvoiceSync,
            revenue_recovery_request::BillingConnectorInvoiceSyncRequest,
            revenue_recovery_response::BillingConnectorInvoiceSyncResponse,
        > = connector_data.connector.get_connector_integration();

        let router_data =
            BillingConnectorInvoiceSyncFlowRouterData::construct_router_data_for_billing_connector_invoice_sync_call(
                state,
                connector_name,
                merchant_connector_account,
                platform,
                id,
            )
            .await
            .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
            .attach_printable(
                "Failed while constructing router data for billing connector psync call",
            )?
            .inner();

        let response = services::execute_connector_processing_step(
            state,
            connector_integration,
            &router_data,
            payments::CallConnectorAction::Trigger,
            None,
            None,
        )
        .await
        .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
        .attach_printable("Failed while fetching billing connector Invoice details")?;

        let additional_recovery_details = match response.response {
            Ok(response) => Ok(response),
            error @ Err(_) => {
                logger::error!(?error);
                Err(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
                    .attach_printable("Failed while fetching billing connector Invoice details")
            }
        }?;
        Ok(Self(additional_recovery_details))
    }

    async fn get_billing_connector_invoice_details(
        should_billing_connector_invoice_api_called: bool,
        state: &SessionState,
        platform: &domain::Platform,
        billing_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        connector_name: &str,
        merchant_reference_id: Option<id_type::PaymentReferenceId>,
    ) -> CustomResult<
        Option<revenue_recovery_response::BillingConnectorInvoiceSyncResponse>,
        errors::RevenueRecoveryError,
    > {
        let response_data = match should_billing_connector_invoice_api_called {
            true => {
                let billing_connector_invoice_id = merchant_reference_id
                    .as_ref()
                    .map(|id| id.get_string_repr())
                    .ok_or(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)?;

                let billing_connector_invoice_details =
                    Self::handle_billing_connector_invoice_sync_call(
                        state,
                        platform,
                        billing_connector_account,
                        connector_name,
                        billing_connector_invoice_id,
                    )
                    .await?;
                Some(billing_connector_invoice_details.inner())
            }
            false => None,
        };

        Ok(response_data)
    }

    fn inner(self) -> revenue_recovery_response::BillingConnectorInvoiceSyncResponse {
        self.0
    }
}

impl BillingConnectorInvoiceSyncFlowRouterData {
    async fn construct_router_data_for_billing_connector_invoice_sync_call(
        state: &SessionState,
        connector_name: &str,
        merchant_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        platform: &domain::Platform,
        billing_connector_invoice_id: &str,
    ) -> CustomResult<Self, errors::RevenueRecoveryError> {
        let auth_type: types::ConnectorAuthType = helpers::MerchantConnectorAccountType::DbVal(
            Box::new(merchant_connector_account.clone()),
        )
        .get_connector_account_details()
        .parse_value("ConnectorAuthType")
        .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)?;

        let connector = common_enums::connector_enums::Connector::from_str(connector_name)
            .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
            .attach_printable("Cannot find connector from the connector_name")?;

        let connector_params =
            hyperswitch_domain_models::connector_endpoints::Connectors::get_connector_params(
                &state.conf.connectors,
                connector,
            )
            .change_context(errors::RevenueRecoveryError::BillingConnectorPaymentsSyncFailed)
            .attach_printable(format!(
                "cannot find connector params for this connector {connector} in this flow",
            ))?;

        let router_data = types::RouterDataV2 {
            flow: PhantomData::<router_flow_types::BillingConnectorInvoiceSync>,
            tenant_id: state.tenant.tenant_id.clone(),
            resource_common_data: flow_common_types::BillingConnectorInvoiceSyncFlowData,
            connector_auth_type: auth_type,
            request: revenue_recovery_request::BillingConnectorInvoiceSyncRequest {
                billing_connector_invoice_id: billing_connector_invoice_id.to_string(),
                connector_params,
            },
            response: Err(types::ErrorResponse::default()),
        };

        let old_router_data =
            flow_common_types::BillingConnectorInvoiceSyncFlowData::to_old_router_data(
                router_data,
            )
            .change_context(errors::RevenueRecoveryError::BillingConnectorInvoiceSyncFailed)
            .attach_printable(
                "Cannot construct router data for making the billing connector invoice api call",
            )?;

        Ok(Self(old_router_data))
    }

    fn inner(self) -> router_types::BillingConnectorInvoiceSyncRouterData {
        self.0
    }
}

#[derive(Clone, Debug)]
pub struct RecoveryPaymentTuple(
    revenue_recovery::RecoveryPaymentIntent,
    revenue_recovery::RecoveryPaymentAttempt,
);

impl RecoveryPaymentTuple {
    pub fn new(
        payment_intent: &revenue_recovery::RecoveryPaymentIntent,
        payment_attempt: &revenue_recovery::RecoveryPaymentAttempt,
    ) -> Self {
        Self(payment_intent.clone(), payment_attempt.clone())
    }

    pub async fn publish_revenue_recovery_event_to_kafka(
        state: &SessionState,
        recovery_payment_tuple: &Self,
        retry_count: Option<i32>,
    ) -> CustomResult<(), errors::RevenueRecoveryError> {
        let recovery_payment_intent = &recovery_payment_tuple.0;
        let recovery_payment_attempt = &recovery_payment_tuple.1;
        let revenue_recovery_feature_metadata = recovery_payment_intent
            .feature_metadata
            .as_ref()
            .and_then(|metadata| metadata.revenue_recovery.as_ref());

        let billing_city = recovery_payment_intent
            .billing_address
            .as_ref()
            .and_then(|billing_address| billing_address.address.as_ref())
            .and_then(|address| address.city.clone())
            .map(Secret::new);

        let billing_state = recovery_payment_intent
            .billing_address
            .as_ref()
            .and_then(|billing_address| billing_address.address.as_ref())
            .and_then(|address| address.state.clone());

        let billing_country = recovery_payment_intent
            .billing_address
            .as_ref()
            .and_then(|billing_address| billing_address.address.as_ref())
            .and_then(|address| address.country);

        let card_info = revenue_recovery_feature_metadata.and_then(|metadata| {
            metadata
                .billing_connector_payment_method_details
                .as_ref()
                .and_then(|details| details.get_billing_connector_card_info())
        });

        #[allow(clippy::as_conversions)]
        let retry_count = Some(retry_count.unwrap_or_else(|| {
            revenue_recovery_feature_metadata
                .map(|data| data.total_retry_count as i32)
                .unwrap_or(0)
        }));

        let event = kafka::revenue_recovery::RevenueRecovery {
            merchant_id: &recovery_payment_intent.merchant_id,
            invoice_amount: recovery_payment_intent.invoice_amount,
            invoice_currency: &recovery_payment_intent.invoice_currency,
            invoice_date: revenue_recovery_feature_metadata.and_then(|data| {
                data.invoice_billing_started_at_time
                    .map(|time| time.assume_utc())
            }),
            invoice_due_date: revenue_recovery_feature_metadata
                .and_then(|data| data.invoice_next_billing_time.map(|time| time.assume_utc())),
            billing_city,
            billing_country: billing_country.as_ref(),
            billing_state,
            attempt_amount: recovery_payment_attempt.amount,
            attempt_currency: &recovery_payment_intent.invoice_currency.clone(),
            attempt_status: &recovery_payment_attempt.attempt_status.clone(),
            pg_error_code: recovery_payment_attempt.error_code.clone(),
            network_advice_code: recovery_payment_attempt.network_advice_code.clone(),
            network_error_code: recovery_payment_attempt.network_decline_code.clone(),
            first_pg_error_code: revenue_recovery_feature_metadata
                .and_then(|data| data.first_payment_attempt_pg_error_code.clone()),
            first_network_advice_code: revenue_recovery_feature_metadata
                .and_then(|data| data.first_payment_attempt_network_advice_code.clone()),
            first_network_error_code: revenue_recovery_feature_metadata
                .and_then(|data| data.first_payment_attempt_network_decline_code.clone()),
            attempt_created_at: recovery_payment_attempt.created_at.assume_utc(),
            payment_method_type: revenue_recovery_feature_metadata
                .map(|data| &data.payment_method_type),
            payment_method_subtype: revenue_recovery_feature_metadata
                .map(|data| &data.payment_method_subtype),
            card_network: card_info
                .as_ref()
                .and_then(|info| info.card_network.as_ref()),
            card_issuer: card_info.and_then(|data| data.card_issuer.clone()),
            retry_count,
            payment_gateway: revenue_recovery_feature_metadata.map(|data| data.connector.as_str()),
        };
        state.event_handler.log_event(&event);
        Ok(())
    }
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug)]
pub struct RecoveryAction {
    pub action: common_types::payments::RecoveryAction,
}

impl RecoveryAction {
    pub fn get_action(
        event_type: webhooks::IncomingWebhookEvent,
        attempt_triggered_by: Option<common_enums::TriggeredBy>,
    ) -> common_types::payments::RecoveryAction {
        match event_type {
            webhooks::IncomingWebhookEvent::PaymentIntentFailure
            | webhooks::IncomingWebhookEvent::PaymentIntentSuccess
            | webhooks::IncomingWebhookEvent::PaymentIntentProcessing
            | webhooks::IncomingWebhookEvent::PaymentIntentPartiallyFunded
            | webhooks::IncomingWebhookEvent::PaymentIntentCancelled
            | webhooks::IncomingWebhookEvent::PaymentIntentCancelFailure
            | webhooks::IncomingWebhookEvent::PaymentIntentAuthorizationSuccess
            | webhooks::IncomingWebhookEvent::PaymentIntentAuthorizationFailure
            | webhooks::IncomingWebhookEvent::PaymentIntentCaptureSuccess
            | webhooks::IncomingWebhookEvent::PaymentIntentCaptureFailure
            | webhooks::IncomingWebhookEvent::PaymentIntentExpired
            | webhooks::IncomingWebhookEvent::PaymentActionRequired
            | webhooks::IncomingWebhookEvent::EventNotSupported
            | webhooks::IncomingWebhookEvent::SourceChargeable
            | webhooks::IncomingWebhookEvent::SourceTransactionCreated
            | webhooks::IncomingWebhookEvent::RefundFailure
            | webhooks::IncomingWebhookEvent::RefundSuccess
            | webhooks::IncomingWebhookEvent::RefundReview
            | webhooks::IncomingWebhookEvent::DisputeOpened
            | webhooks::IncomingWebhookEvent::DisputeExpired
            | webhooks::IncomingWebhookEvent::DisputeAccepted
            | webhooks::IncomingWebhookEvent::DisputeCancelled
            | webhooks::IncomingWebhookEvent::DisputeChallenged
            | webhooks::IncomingWebhookEvent::DisputeWon
            | webhooks::IncomingWebhookEvent::DisputeLost
            | webhooks::IncomingWebhookEvent::MandateActive
            | webhooks::IncomingWebhookEvent::MandateRevoked
            | webhooks::IncomingWebhookEvent::MandateActionRequired
            | webhooks::IncomingWebhookEvent::EndpointVerification
            | webhooks::IncomingWebhookEvent::PaymentIntentExtendAuthorizationSuccess
            | webhooks::IncomingWebhookEvent::PaymentIntentExtendAuthorizationFailure
            | webhooks::IncomingWebhookEvent::ExternalAuthenticationARes
            | webhooks::IncomingWebhookEvent::FrmApproved
            | webhooks::IncomingWebhookEvent::FrmRejected
            | webhooks::IncomingWebhookEvent::PayoutSuccess
            | webhooks::IncomingWebhookEvent::PayoutFailure
            | webhooks::IncomingWebhookEvent::PayoutProcessing
            | webhooks::IncomingWebhookEvent::PayoutCancelled
            | webhooks::IncomingWebhookEvent::PayoutCreated
            | webhooks::IncomingWebhookEvent::PayoutExpired
            | webhooks::IncomingWebhookEvent::PayoutReversed
            | webhooks::IncomingWebhookEvent::InvoiceGenerated
            | webhooks::IncomingWebhookEvent::SetupWebhook
            | webhooks::IncomingWebhookEvent::PaymentAssociatedDataUpdate => {
                common_types::payments::RecoveryAction::InvalidAction
            }
            webhooks::IncomingWebhookEvent::RecoveryPaymentFailure => match attempt_triggered_by {
                Some(common_enums::TriggeredBy::Internal) => {
                    common_types::payments::RecoveryAction::NoAction
                }
                Some(common_enums::TriggeredBy::External) | None => {
                    common_types::payments::RecoveryAction::ScheduleFailedPayment
                }
            },
            webhooks::IncomingWebhookEvent::RecoveryPaymentSuccess => match attempt_triggered_by {
                Some(common_enums::TriggeredBy::Internal) => {
                    common_types::payments::RecoveryAction::NoAction
                }
                Some(common_enums::TriggeredBy::External) | None => {
                    common_types::payments::RecoveryAction::SuccessPaymentExternal
                }
            },
            webhooks::IncomingWebhookEvent::RecoveryPaymentPending => {
                common_types::payments::RecoveryAction::PendingPayment
            }
            webhooks::IncomingWebhookEvent::RecoveryInvoiceCancel => {
                common_types::payments::RecoveryAction::CancelInvoice
            }
        }
    }

    /// Maps the status of an attempt to the recovery event it is equivalent to, so that the
    /// revenue recovery API decides the action the same way the billing connector webhooks do.
    ///
    /// A partial charge is treated as a failure: the invoice is still owed the remainder, so a
    /// retry has to be scheduled for it.
    pub fn get_event_for_attempt_status(
        attempt_status: common_enums::AttemptStatus,
    ) -> webhooks::IncomingWebhookEvent {
        use common_enums::AttemptStatus;
        match attempt_status {
            AttemptStatus::Charged => webhooks::IncomingWebhookEvent::RecoveryPaymentSuccess,
            AttemptStatus::PartialCharged
            | AttemptStatus::PartialChargedAndChargeable
            | AttemptStatus::Failure
            | AttemptStatus::AuthenticationFailed
            | AttemptStatus::RouterDeclined
            | AttemptStatus::AuthorizationFailed
            | AttemptStatus::CaptureFailed
            | AttemptStatus::IntegrityFailure
            | AttemptStatus::Expired => webhooks::IncomingWebhookEvent::RecoveryPaymentFailure,
            AttemptStatus::Started
            | AttemptStatus::AuthenticationPending
            | AttemptStatus::AuthenticationSuccessful
            | AttemptStatus::Authorized
            | AttemptStatus::PartiallyAuthorized
            | AttemptStatus::Authorizing
            | AttemptStatus::CaptureInitiated
            | AttemptStatus::CaptureReview
            | AttemptStatus::Unresolved
            | AttemptStatus::Pending
            | AttemptStatus::PaymentMethodAwaited
            | AttemptStatus::ConfirmationAwaited
            | AttemptStatus::DeviceDataCollectionPending => {
                webhooks::IncomingWebhookEvent::RecoveryPaymentPending
            }
            AttemptStatus::CodInitiated
            | AttemptStatus::Voided
            | AttemptStatus::VoidedPostCharge
            | AttemptStatus::VoidInitiated
            | AttemptStatus::VoidFailed
            | AttemptStatus::AutoRefunded => webhooks::IncomingWebhookEvent::EventNotSupported,
        }
    }

    pub fn is_invalid_action(&self) -> bool {
        matches!(
            self.action,
            common_types::payments::RecoveryAction::InvalidAction
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn handle_action(
        &self,
        state: &SessionState,
        business_profile: &domain::Profile,
        platform: &domain::Platform,
        billing_connector_account: &hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
        mca_retry_threshold: u16,
        intent_retry_count: u16,
        recovery_tuple: &(
            Option<revenue_recovery::RecoveryPaymentAttempt>,
            revenue_recovery::RecoveryPaymentIntent,
        ),
    ) -> CustomResult<webhooks::WebhookResponseTracker, errors::RevenueRecoveryError> {
        match self.action {
            common_types::payments::RecoveryAction::CancelInvoice => {
                let (_, recovery_intent) = recovery_tuple;
                let key_store = platform.get_processor().get_key_store();
                let storage_scheme = platform.get_processor().get_storage_scheme();
                let payment_intent = state
                    .store
                    .find_payment_intent_by_id(
                        &recovery_intent.payment_id,
                        key_store,
                        storage_scheme,
                    )
                    .await
                    .change_context(errors::RevenueRecoveryError::PaymentIntentFetchFailed)
                    .attach_printable("failed to fetch the payment intent to cancel")?;
                let cancelled = core::revenue_recovery::cancel_invoice_workflows(
                    state,
                    key_store,
                    storage_scheme,
                    payment_intent,
                )
                .await?;
                match cancelled {
                    Ok(updated_intent) => Ok(webhooks::WebhookResponseTracker::Payment {
                        payment_id: updated_intent.id,
                        status: updated_intent.status,
                    }),
                    Err(refusal) => {
                        logger::info!("Invoice cancel webhook took no recovery action: {refusal}");
                        Ok(webhooks::WebhookResponseTracker::NoEffect)
                    }
                }
            }
            common_types::payments::RecoveryAction::ScheduleFailedPayment => {
                let recovery_algorithm_type = business_profile
                    .revenue_recovery_retry_algorithm_type
                    .ok_or(report!(
                        errors::RevenueRecoveryError::RetryAlgorithmTypeNotFound
                    ))?;
                match recovery_algorithm_type {
                    api_enums::RevenueRecoveryAlgorithmType::Monitoring => {
                        logger::info!(
                            "Profile is in monitoring mode, skipping recovery scheduling"
                        );
                        Ok(webhooks::WebhookResponseTracker::NoEffect)
                    }
                    revenue_recovery_retry_type => {
                        handle_schedule_failed_payment(
                            billing_connector_account,
                            intent_retry_count,
                            mca_retry_threshold,
                            state,
                            platform,
                            recovery_tuple,
                            business_profile,
                            revenue_recovery_retry_type,
                        )
                        .await
                    }
                }
            }
            common_types::payments::RecoveryAction::SuccessPaymentExternal => {
                logger::info!("Payment has been succeeded via external system");
                Ok(webhooks::WebhookResponseTracker::NoEffect)
            }
            common_types::payments::RecoveryAction::PendingPayment => {
                logger::info!(
                    "Pending transactions are not consumed by the revenue recovery webhooks"
                );
                Ok(webhooks::WebhookResponseTracker::NoEffect)
            }
            common_types::payments::RecoveryAction::NoAction => {
                logger::info!(
                    "No Recovery action is taken place for recovery event and attempt triggered_by"
                );
                Ok(webhooks::WebhookResponseTracker::NoEffect)
            }
            common_types::payments::RecoveryAction::InvalidAction => {
                logger::error!("Invalid Revenue recovery action state has been received");
                Ok(webhooks::WebhookResponseTracker::NoEffect)
            }
        }
    }
}

/// The card info table's row for a card bin, or `None` when there is no bin, no row or the lookup
/// fails.
pub(crate) async fn get_card_bin_info(
    state: &SessionState,
    card_isin: Option<&str>,
) -> Option<diesel_models::cards_info::CardInfo> {
    state
        .store
        .get_card_info(card_isin?)
        .await
        .map_err(|error| services::logger::warn!(card_info_error=?error))
        .ok()
        .flatten()
}
