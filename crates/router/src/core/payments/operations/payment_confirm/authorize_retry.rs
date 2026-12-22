use api_models::enums::FrmSuggestion;
use async_trait::async_trait;
use common_utils::id_type;
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    payments::HeaderPayload, router_flow_types::payments::AuthorizeRetry,
    router_request_types::PaymentsAuthorizeRetryData,
};
use hyperswitch_interfaces::api::ConnectorSpecifications;
use router_env::instrument;

use super::PaymentConfirm;
use crate::{
    core::{
        configs::dimension_state,
        errors::{self, RouterResult, StorageErrorExt},
        payments::{
            helpers, operations,
            operations::{
                payment_status::get_tracker_for_sync, BoxedOperation, Domain, GetTracker,
                Operation, UpdateTracker, ValidateRequest,
            },
            PaymentData,
        },
    },
    events::audit_events::{AuditEvent, AuditEventType},
    routes::{app::ReqState, SessionState},
    services,
    types::{api, domain, storage},
};

type RetryOperation<'a> =
    BoxedOperation<'a, AuthorizeRetry, api::PaymentsRetrieveRequest, PaymentData<AuthorizeRetry>>;

// Native retry enters confirm with a stored attempt instead of a new payment request.
impl Operation<AuthorizeRetry, api::PaymentsRetrieveRequest> for PaymentConfirm {
    type Data = PaymentData<AuthorizeRetry>;

    fn to_validate_request(
        &self,
    ) -> RouterResult<
        &(dyn ValidateRequest<AuthorizeRetry, api::PaymentsRetrieveRequest, Self::Data>
              + Send
              + Sync),
    > {
        Ok(self)
    }

    fn to_get_tracker(
        &self,
    ) -> RouterResult<
        &(dyn GetTracker<AuthorizeRetry, Self::Data, api::PaymentsRetrieveRequest> + Send + Sync),
    > {
        Ok(self)
    }

    fn to_domain(
        &self,
    ) -> RouterResult<&dyn Domain<AuthorizeRetry, api::PaymentsRetrieveRequest, Self::Data>> {
        Ok(self)
    }

    fn to_update_tracker(
        &self,
    ) -> RouterResult<
        &(dyn UpdateTracker<AuthorizeRetry, Self::Data, api::PaymentsRetrieveRequest>
              + Send
              + Sync),
    > {
        Ok(self)
    }
}

impl Operation<AuthorizeRetry, api::PaymentsRetrieveRequest> for &PaymentConfirm {
    type Data = PaymentData<AuthorizeRetry>;

    fn to_validate_request(
        &self,
    ) -> RouterResult<
        &(dyn ValidateRequest<AuthorizeRetry, api::PaymentsRetrieveRequest, Self::Data>
              + Send
              + Sync),
    > {
        Ok(*self)
    }

    fn to_get_tracker(
        &self,
    ) -> RouterResult<
        &(dyn GetTracker<AuthorizeRetry, Self::Data, api::PaymentsRetrieveRequest> + Send + Sync),
    > {
        Ok(*self)
    }

    fn to_domain(
        &self,
    ) -> RouterResult<&dyn Domain<AuthorizeRetry, api::PaymentsRetrieveRequest, Self::Data>> {
        Ok(*self)
    }

    fn to_update_tracker(
        &self,
    ) -> RouterResult<
        &(dyn UpdateTracker<AuthorizeRetry, Self::Data, api::PaymentsRetrieveRequest>
              + Send
              + Sync),
    > {
        Ok(*self)
    }
}

impl ValidateRequest<AuthorizeRetry, api::PaymentsRetrieveRequest, PaymentData<AuthorizeRetry>>
    for PaymentConfirm
{
    #[instrument(skip_all, err(Debug))]
    fn validate_request<'a>(
        &'a self,
        request: &api::PaymentsRetrieveRequest,
        processor: &domain::Processor,
    ) -> RouterResult<(RetryOperation<'a>, operations::ValidateResult)> {
        let validation = helpers::validate_payment_retrieve_request(request, processor)?;
        if !matches!(request.resource_id, api::PaymentIdType::PaymentAttemptId(_))
            || request.merchant_connector_details.is_some()
        {
            return Err(errors::ApiErrorResponse::PreconditionFailed {
                message: "Native retry requires a source attempt without connector overrides"
                    .to_owned(),
            }
            .into());
        }
        Ok((Box::new(self), validation))
    }
}

#[async_trait]
impl GetTracker<AuthorizeRetry, PaymentData<AuthorizeRetry>, api::PaymentsRetrieveRequest>
    for PaymentConfirm
{
    #[instrument(skip_all, err(Debug))]
    async fn get_trackers<'a>(
        &'a self,
        state: &'a SessionState,
        payment_id: &api::PaymentIdType,
        request: &api::PaymentsRetrieveRequest,
        platform: &domain::Platform,
        _auth_flow: services::AuthFlow,
        _flow_kind: operations::PaymentFlowKind,
        _header: &HeaderPayload,
        _payment_method_fetch_data: operations::PaymentMethodFetchData,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        _prefetched: Option<operations::PaymentPreFetchedInformation>,
        profile_id: Option<&id_type::ProfileId>,
    ) -> RouterResult<
        operations::GetTrackerResponse<
            'a,
            AuthorizeRetry,
            api::PaymentsRetrieveRequest,
            PaymentData<AuthorizeRetry>,
        >,
    > {
        // Fetch the latest payment data after PSync has persisted the failure.
        let trackers = Box::pin(get_tracker_for_sync(
            payment_id,
            platform,
            state,
            request,
            self,
            platform.get_processor().get_storage_scheme(),
            dimensions,
            None,
            profile_id,
        ))
        .await?;
        let data = &trackers.payment_data;
        if data.payment_attempt.status != storage::enums::AttemptStatus::Failure
            || data.payment_intent.active_attempt.get_id() != data.payment_attempt.attempt_id
            || data.payment_attempt.merchant_connector_id.is_none()
            || !helpers::is_native_retry_collection(&data.payment_intent, &data.payment_attempt)
        {
            return Err(errors::ApiErrorResponse::PreconditionFailed {
                message: "Native retry source is no longer the active failed collection".to_owned(),
            }
            .into());
        }
        Ok(trackers)
    }

    #[instrument(
        skip_all,
        err(Debug),
        fields(
            payment_id = %data.payment_intent.payment_id.get_string_repr(),
            attempt_id = %data.payment_attempt.attempt_id,
        )
    )]
    async fn validate_request_with_state(
        &self,
        state: &SessionState,
        _request: &api::PaymentsRetrieveRequest,
        data: &mut PaymentData<AuthorizeRetry>,
        _profile: &domain::Profile,
        _dimensions: &dimension_state::DimensionsWithProcessorMerchantIdAndOrgIdAndProfileId,
    ) -> RouterResult<()> {
        let attempt_count = data
            .payment_intent
            .attempt_count
            .checked_add(1)
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Native retry attempt count overflow")?;
        let connector_name = data
            .payment_attempt
            .connector
            .as_deref()
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Source connector is missing while preparing native retry")?;
        let connector = api::ConnectorData::get_connector_by_name(
            &state.conf.connectors,
            connector_name,
            api::GetToken::Connector,
            data.payment_attempt.merchant_connector_id.clone(),
        )
        .attach_printable("Unable to resolve source connector for native retry")?;
        let request = PaymentsAuthorizeRetryData {
            connector_transaction_id: data
                .payment_attempt
                .get_connector_payment_id()
                .ok_or(errors::ApiErrorResponse::ResourceIdNotFound)
                .attach_printable("Source connector transaction ID is missing for native retry")?
                .to_owned(),
            attempt_count,
            feature_metadata: data
                .payment_intent
                .get_optional_feature_metadata()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to parse native retry feature metadata")?,
        };
        let mut attempt = data.payment_attempt.clone();
        let now = common_utils::date_time::now();
        attempt.attempt_id = attempt.payment_id.get_attempt_id(attempt_count);
        attempt.status = storage::enums::AttemptStatus::Pending;
        attempt.retry_type = Some(storage::enums::RetryType::AutoRetry);
        attempt.created_at = now;
        attempt.modified_at = now;
        attempt.last_synced = None;
        attempt.error_code = None;
        attempt.error_message = None;
        attempt.error_reason = None;
        attempt.unified_code = None;
        attempt.unified_message = None;
        attempt.error_details = None;
        attempt.encoded_data = None;
        attempt.connector_metadata = connector
            .connector
            .get_native_retry_attempt_metadata(&request);

        // Build router data using the retry ID. Persistence happens in update_trackers.
        data.payment_attempt = attempt;
        Ok(())
    }
}

#[async_trait]
impl UpdateTracker<AuthorizeRetry, PaymentData<AuthorizeRetry>, api::PaymentsRetrieveRequest>
    for PaymentConfirm
{
    #[instrument(
        skip_all,
        err(Debug),
        fields(
            payment_id = %data.payment_intent.payment_id.get_string_repr(),
            attempt_id = %data.payment_attempt.attempt_id,
        )
    )]
    async fn update_trackers<'a>(
        &'a self,
        state: &'a SessionState,
        req_state: ReqState,
        processor: &domain::Processor,
        mut data: PaymentData<AuthorizeRetry>,
        _frm_suggestion: Option<FrmSuggestion>,
        _header: HeaderPayload,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<(RetryOperation<'a>, PaymentData<AuthorizeRetry>)> {
        let source = &data.previous_db_records.0;
        if data.payment_attempt.connector != source.connector
            || data.payment_attempt.merchant_connector_id != source.merchant_connector_id
            || data.payment_attempt.get_connector_payment_id() != source.get_connector_payment_id()
        {
            return Err(errors::ApiErrorResponse::PreconditionFailed {
                message: "Native retry must use the source connector, account and transaction ID"
                    .to_owned(),
            }
            .into());
        }
        let attempt_count = data
            .payment_intent
            .attempt_count
            .checked_add(1)
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Native retry attempt count overflow")?;
        // Persist the retry as the active attempt before connector execution.
        let attempt = state
            .store
            .insert_payment_attempt(
                data.payment_attempt,
                processor.get_storage_scheme(),
                processor.get_key_store(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to insert native retry attempt")?;
        data.payment_intent = state
            .store
            .update_payment_intent(
                data.payment_intent,
                storage::PaymentIntentUpdate::StatusAndAttemptUpdate {
                    status: storage::enums::IntentStatus::Processing,
                    active_attempt_id: attempt.attempt_id.clone(),
                    attempt_count,
                    updated_by: processor.get_storage_scheme().inner().to_string(),
                },
                processor.get_key_store(),
                processor.get_storage_scheme(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
            .attach_printable("Unable to activate native retry attempt on the payment intent")?;
        data.payment_attempt = attempt;
        // Schedule reconciliation before sending the retry, including uncertain outcomes.
        schedule_sync(state, processor, &data.payment_attempt).await?;
        req_state
            .event_context
            .event(AuditEvent::new(AuditEventType::PaymentConfirm {
                client_src: data.payment_attempt.client_source.clone(),
                client_ver: data.payment_attempt.client_version.clone(),
                frm_message: Box::new(None),
            }))
            .with(data.to_event())
            .emit();
        Ok((Box::new(self), data))
    }
}

async fn schedule_sync(
    state: &SessionState,
    processor: &domain::Processor,
    attempt: &storage::PaymentAttempt,
) -> RouterResult<()> {
    if attempt.status.is_terminal_status() {
        return Ok(());
    }
    let connector = attempt
        .connector
        .as_deref()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Connector is missing while scheduling native retry PSync")?
        .parse::<api::enums::Connector>()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Invalid connector name while scheduling native retry PSync")?;
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(processor.get_processor_merchant_id())
        .with_connector(connector);
    let schedule_time = crate::workflows::payment_sync::get_sync_process_schedule_time(
        state.store.as_ref(),
        state.superposition_service.as_ref(),
        &dimensions,
        0,
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Unable to resolve native retry PSync schedule")?;
    if let Some(schedule_time) = schedule_time {
        crate::core::payments::add_process_sync_task(
            state.store.as_ref(),
            attempt,
            schedule_time,
            state.conf.application_source,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to create PSync task for native retry attempt")?;
    }
    Ok(())
}
