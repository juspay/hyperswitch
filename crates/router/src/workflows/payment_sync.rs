#[cfg(feature = "v2")]
use common_utils::ext_traits::AsyncExt;
use common_utils::ext_traits::{OptionExt, ValueExt};
use diesel_models::process_tracker::business_status;
use error_stack::ResultExt;
use router_env::logger;
use scheduler::{
    consumer::{self, workflows::ProcessTrackerWorkflow},
    errors as sch_errors, utils as scheduler_utils,
};

#[cfg(feature = "v2")]
use crate::workflows::revenue_recovery::update_token_expiry_based_on_schedule_time;
use crate::{
    consts,
    core::{
        configs::dimension_state,
        errors::StorageErrorExt,
        payments::{self as payment_flows, operations},
    },
    db::StorageInterface,
    errors,
    routes::SessionState,
    services,
    types::{
        api, domain,
        storage::{self, enums},
    },
    utils,
};

/// Returns no context when lock contention has already rescheduled the task.
#[cfg(all(feature = "v1", feature = "retry"))]
async fn prepare_payment_sync(
    state: &SessionState,
    tracking_data: &api::PaymentsRetrieveRequest,
    platform: &domain::Platform,
    process: &storage::ProcessTracker,
) -> Result<
    Option<(
        Option<crate::core::api_locking::LockAction>,
        Option<operations::PaymentPreFetchedInformation>,
        bool,
    )>,
    sch_errors::ProcessTrackerError,
> {
    let processor = platform.get_processor();
    let merchant_id = tracking_data
        .merchant_id
        .as_ref()
        .get_required_value("merchant_id")?;
    let (payment_intent, payment_attempt) =
        operations::payment_status::get_payment_intent_payment_attempt(
            state,
            &tracking_data.resource_id,
            &processor.get_processor_merchant_id(),
            processor.get_key_store(),
            processor.get_storage_scheme(),
            None,
        )
        .await?;
    let is_native_retry_collection =
        payment_flows::helpers::is_native_retry_collection(&payment_intent, &payment_attempt);

    match is_native_retry_collection {
        true => {
            let lock = crate::core::api_locking::LockAction::Hold {
                input: crate::core::api_locking::LockingInput {
                    unique_locking_key: payment_intent.payment_id.get_string_repr().to_owned(),
                    api_identifier: crate::routes::lock_utils::ApiIdentifier::Payments,
                    override_lock_retries: None,
                },
            };
            match lock
                .clone()
                .perform_locking_action(state, merchant_id.clone())
                .await
            {
                Ok(()) => {
                    // Reload under the payment lock; the initial read may already be stale.
                    Ok(Some((Some(lock), None, is_native_retry_collection)))
                }
                Err(error) => match error.current_context() {
                    errors::ApiErrorResponse::ResourceBusy => {
                        retry_sync_task(
                            state.store.as_ref(),
                            state.superposition_service.as_ref(),
                            payment_attempt
                                .connector
                                .clone()
                                .ok_or(sch_errors::ProcessTrackerError::MissingRequiredField)?,
                            merchant_id.clone(),
                            process.clone(),
                        )
                        .await?;
                        Ok(None)
                    }
                    _ => Err(error.into()),
                },
            }
        }
        false => Ok(Some((
            None,
            Some(operations::PaymentPreFetchedInformation {
                payment_intent,
                payment_attempt,
            }),
            is_native_retry_collection,
        ))),
    }
}

pub struct PaymentsSyncWorkflow;

#[async_trait::async_trait]
impl ProcessTrackerWorkflow<SessionState> for PaymentsSyncWorkflow {
    #[cfg(feature = "v2")]
    async fn execute_workflow<'a>(
        &'a self,
        _state: &'a SessionState,
        _process: storage::ProcessTracker,
    ) -> Result<(), sch_errors::ProcessTrackerError> {
        todo!()
    }

    #[cfg(feature = "v1")]
    async fn execute_workflow<'a>(
        &'a self,
        state: &'a SessionState,
        process: storage::ProcessTracker,
    ) -> Result<(), sch_errors::ProcessTrackerError> {
        let db: &dyn StorageInterface = &*state.store;
        let tracking_data: api::PaymentsRetrieveRequest = process
            .tracking_data
            .clone()
            .parse_value("PaymentsRetrieveRequest")?;
        let merchant_id = tracking_data
            .merchant_id
            .as_ref()
            .get_required_value("merchant_id")?;
        let key_store_master_key = db.get_master_key().to_vec().into();
        let key_store = state
            .accounts_store
            .get_merchant_key_store_by_merchant_id(merchant_id, &key_store_master_key)
            .await?;

        let merchant_account = state
            .accounts_store
            .find_merchant_account_by_merchant_id(merchant_id, &key_store)
            .await?;

        let platform = domain::Platform::new(
            merchant_account.clone(),
            key_store.clone(),
            merchant_account.clone(),
            key_store.clone(),
            None,
        );
        let dimensions = dimension_state::Dimensions::new()
            .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
            .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
        #[cfg(feature = "retry")]
        let (lock, fetched, is_native_retry_collection) =
            match prepare_payment_sync(state, &tracking_data, &platform, &process).await? {
                Some(context) => context,
                None => return Ok(()),
            };
        #[cfg(not(feature = "retry"))]
        let fetched = None;
        // TODO: Add support for ReqState in PT flows
        let sync_result = Box::pin(payment_flows::payments_operation_core::<
            api::PSync,
            _,
            _,
            _,
            payment_flows::PaymentData<api::PSync>,
        >(
            state,
            state.get_req_state(),
            &platform,
            None,
            operations::PaymentStatus,
            tracking_data.clone(),
            payment_flows::CallConnectorAction::Trigger,
            None,
            services::AuthFlow::Client,
            None,
            hyperswitch_domain_models::payments::HeaderPayload::default(),
            &dimensions,
            fetched,
        ))
        .await;
        #[cfg(feature = "retry")]
        if let Some(lock) = lock {
            lock.free_lock_action(state, merchant_id.clone()).await?;
        }
        let (mut payment_data, _, _, _) = sync_result?;

        #[cfg(feature = "retry")]
        let is_superseded_attempt = matches!(
            &tracking_data.resource_id,
            api::PaymentIdType::PaymentAttemptId(id)
                if id != &payment_data.payment_intent.active_attempt.get_id()
        );

        #[cfg(feature = "retry")]
        let should_complete_superseded_task = is_native_retry_collection && is_superseded_attempt;
        #[cfg(not(feature = "retry"))]
        let should_complete_superseded_task = false;

        let terminal_status = [
            enums::AttemptStatus::RouterDeclined,
            enums::AttemptStatus::Charged,
            enums::AttemptStatus::AutoRefunded,
            enums::AttemptStatus::Voided,
            enums::AttemptStatus::VoidFailed,
            enums::AttemptStatus::CaptureFailed,
            enums::AttemptStatus::Failure,
        ];

        let is_post_capture_void_attempted_state =
            payment_data.payment_intent.is_post_capture_void_applied()
                || payment_data.payment_intent.is_post_capture_void_pending();

        match &payment_data.payment_attempt.status {
            status
                if should_complete_superseded_task
                    || terminal_status.contains(status)
                    || is_post_capture_void_attempted_state =>
            {
                state
                    .store
                    .as_scheduler()
                    .finish_process_with_business_status(process, business_status::COMPLETED_BY_PT)
                    .await?
            }
            _ => {
                let connector = payment_data
                    .payment_attempt
                    .connector
                    .clone()
                    .ok_or(sch_errors::ProcessTrackerError::MissingRequiredField)?;

                let is_last_retry = retry_sync_task(
                    db,
                    state.superposition_service.as_ref(),
                    connector,
                    payment_data.payment_attempt.merchant_id.clone(),
                    process,
                )
                .await?;

                // If the payment status is still processing and there is no connector transaction_id
                // then change the payment status to failed if all retries exceeded
                if is_last_retry
                    && payment_data.payment_attempt.status == enums::AttemptStatus::Pending
                    && payment_data
                        .payment_attempt
                        .get_connector_payment_id()
                        .is_none()
                {
                    let payment_intent_update = hyperswitch_domain_models::payments::payment_intent::PaymentIntentUpdate::PGStatusUpdate { status: api_models::enums::IntentStatus::Failed,updated_by: merchant_account.storage_scheme.to_string(), incremental_authorization_allowed: Some(false), feature_metadata: payment_data.payment_intent.feature_metadata.clone(), };
                    let payment_attempt_update =
                        hyperswitch_domain_models::payments::payment_attempt::PaymentAttemptUpdate::ErrorUpdate {
                            connector: None,
                            account_information: None,
                            status: api_models::enums::AttemptStatus::Failure,
                            error_code: None,
                            error_message: None,
                            error_reason: Some(Some(
                                consts::REQUEST_TIMEOUT_ERROR_MESSAGE_FROM_PSYNC.to_string(),
                            )),
                            amount_capturable: Some(common_utils::types::MinorUnit::new(0)),
                            updated_by: merchant_account.storage_scheme.to_string(),
                            unified_code: None,
                            unified_message: None,
                            standardised_code: None,
                            description: None,
                            user_guidance_message: None,
                            connector_transaction_id: None,
                            connector_response_reference_id: None,
                            payment_method_data: None,
                            authentication_type: None,
                            issuer_error_code: None,
                            issuer_error_message: None,
                            network_details: None,
                            network_error_message: None,
                            advice_message: None,
                            encrypted_payment_method_data: None,
                            recommended_action: None,
                            card_network: payment_data.payment_attempt.extract_card_network(),
                        };

                    payment_data.payment_attempt = db
                        .update_payment_attempt_with_attempt_id(
                            payment_data.payment_attempt,
                            payment_attempt_update,
                            platform.get_processor().get_storage_scheme(),
                            platform.get_processor().get_key_store(),
                        )
                        .await
                        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

                    payment_data.payment_intent = db
                        .update_payment_intent(
                            payment_data.payment_intent,
                            payment_intent_update,
                            platform.get_processor().get_key_store(),
                            platform.get_processor().get_storage_scheme(),
                        )
                        .await
                        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

                    let profile_id = payment_data
                        .payment_intent
                        .profile_id
                        .as_ref()
                        .get_required_value("profile_id")
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Could not find profile_id in payment intent")?;

                    let business_profile = state
                        .accounts_store
                        .find_business_profile_by_profile_id(&key_store, profile_id)
                        .await
                        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                            id: profile_id.get_string_repr().to_owned(),
                        })?;

                    // Trigger the outgoing webhook to notify the merchant about failed payment
                    let operation = operations::PaymentStatus;
                    Box::pin(utils::trigger_payments_webhook(
                        &platform,
                        business_profile,
                        payment_data,
                        state,
                        operation,
                    ))
                    .await
                    .map_err(|error| logger::warn!(payments_outgoing_webhook_error=?error))
                    .ok();
                }
            }
        };
        Ok(())
    }

    async fn error_handler<'a>(
        &'a self,
        state: &'a SessionState,
        process: storage::ProcessTracker,
        error: sch_errors::ProcessTrackerError,
    ) -> errors::CustomResult<(), sch_errors::ProcessTrackerError> {
        consumer::consumer_error_handler(state.store.as_scheduler(), process, error).await
    }
}

/// Get the next schedule time
///
/// The schedule time can be configured in configs by this key `pt_mapping_trustpay`
/// ```json
/// {
///     "default_mapping": {
///         "start_after": 60,
///         "frequency": [300],
///         "count": [5]
///     },
///     "max_retries_count": 5
/// }
/// ```
///
/// This config represents
///
/// `start_after`: The first psync should happen after 60 seconds
///
/// `frequencies`: Do 5 retries with an interval of 300 seconds between them.
///     After than do 2 retries with an interval of 1800 seconds.
pub async fn get_sync_process_schedule_time(
    db: &dyn StorageInterface,
    superposition_client: &external_services::superposition::SuperpositionClient,
    dimensions: &dimension_state::DimensionsWithProcessorMerchantIdAndConnector,
    retry_count: i32,
) -> Result<Option<time::PrimitiveDateTime>, errors::ProcessTrackerError> {
    let mapping = dimensions
        .get_pt_mapping_payment_sync(db, superposition_client, None)
        .await;
    let time_delta = scheduler_utils::get_schedule_time(mapping, retry_count);

    Ok(scheduler_utils::get_time_from_delta(time_delta))
}

/// Schedule the task for retry
///
/// Returns bool which indicates whether this was the last retry or not
pub async fn retry_sync_task(
    db: &dyn StorageInterface,
    superposition_client: &external_services::superposition::SuperpositionClient,
    connector: String,
    merchant_id: common_utils::id_type::MerchantId,
    pt: storage::ProcessTracker,
) -> Result<bool, sch_errors::ProcessTrackerError> {
    let connector_enum = connector
        .parse::<common_enums::connector_enums::Connector>()
        .map_err(|_| sch_errors::ProcessTrackerError::UnexpectedFlow)?;
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(merchant_id.into())
        .with_connector(connector_enum);
    let schedule_time =
        get_sync_process_schedule_time(db, superposition_client, &dimensions, pt.retry_count + 1)
            .await?;

    match schedule_time {
        Some(s_time) => {
            db.as_scheduler().retry_process(pt, s_time).await?;
            Ok(false)
        }
        None => {
            db.as_scheduler()
                .finish_process_with_business_status(pt, business_status::RETRIES_EXCEEDED)
                .await?;
            Ok(true)
        }
    }
}

/// Schedule the task for retry and update redis token expiry time
///
/// Returns bool which indicates whether this was the last retry or not
#[cfg(feature = "v2")]
pub async fn recovery_retry_sync_task(
    state: &SessionState,
    connector_customer_id: Option<String>,
    connector: String,
    merchant_id: common_utils::id_type::MerchantId,
    pt: storage::ProcessTracker,
) -> Result<bool, sch_errors::ProcessTrackerError> {
    let db = &*state.store;
    let connector_enum = connector
        .parse::<common_enums::connector_enums::Connector>()
        .map_err(|_| sch_errors::ProcessTrackerError::UnexpectedFlow)?;
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(merchant_id.into())
        .with_connector(connector_enum);
    let schedule_time = get_sync_process_schedule_time(
        db,
        state.superposition_service.as_ref(),
        &dimensions,
        pt.retry_count + 1,
    )
    .await?;

    match schedule_time {
        Some(s_time) => {
            db.as_scheduler().retry_process(pt, s_time).await?;

            connector_customer_id
                .async_map(|id| async move {
                    let _ = update_token_expiry_based_on_schedule_time(state, &id, s_time)
                        .await
                        .map_err(|e| {
                            logger::error!(
                                error = ?e,
                                connector_customer_id = %id,
                                "Failed to update the token expiry time in redis"
                            );
                            e
                        });
                })
                .await;

            Ok(false)
        }
        None => {
            db.as_scheduler()
                .finish_process_with_business_status(pt, business_status::RETRIES_EXCEEDED)
                .await?;
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use scheduler::consumer::types::process_data;

    use super::*;

    #[test]
    fn test_get_default_schedule_time() {
        let schedule_time_delta =
            scheduler_utils::get_schedule_time(process_data::ConnectorPTMapping::default(), 0)
                .unwrap();
        let first_retry_time_delta =
            scheduler_utils::get_schedule_time(process_data::ConnectorPTMapping::default(), 1)
                .unwrap();
        let cpt_default = process_data::ConnectorPTMapping::default().default_mapping;
        assert_eq!(
            vec![schedule_time_delta, first_retry_time_delta],
            vec![
                cpt_default.start_after,
                cpt_default.frequencies.first().unwrap().0
            ]
        );
    }
}
