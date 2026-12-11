use async_trait::async_trait;
use hyperswitch_domain_models::{
    payments::HeaderPayload,
    router_flow_types::payments::AuthorizeRetry,
    router_request_types::{CurrentFlowInfo, PaymentsAuthorizeRetryData},
};
use hyperswitch_interfaces::api::{ConnectorCommon, ConnectorSpecifications};
use router_env::logger;

use crate::{
    core::{
        configs::dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
        errors::{ConnectorErrorExt, RouterResult},
        payments::{
            self, access_token,
            callback_urls::ConnectorCallbackUrls,
            flows::{ConstructFlowSpecificData, Feature},
            gateway::context::RouterGatewayContext,
            helpers,
            operations::{self, payment_response::payment_response_update_tracker, BoxedOperation},
            CallConnectorAction, PaymentConfirm, PaymentData, TokenizationAction,
        },
    },
    routes::{app::ReqState, SessionState},
    services,
    types::{self, api, domain, storage::enums},
};

type RetryRouterData =
    types::RouterData<AuthorizeRetry, PaymentsAuthorizeRetryData, types::PaymentsResponseData>;

#[async_trait]
impl
    ConstructFlowSpecificData<
        AuthorizeRetry,
        PaymentsAuthorizeRetryData,
        types::PaymentsResponseData,
    > for PaymentData<AuthorizeRetry>
{
    async fn construct_router_data<'a>(
        &self,
        state: &SessionState,
        connector_id: &str,
        processor: &domain::Processor,
        profile: &domain::Profile,
        mca: &helpers::MerchantConnectorAccountType,
        recipient: Option<types::MerchantRecipientData>,
        header: Option<HeaderPayload>,
        payment_method: Option<enums::PaymentMethod>,
        payment_method_type: Option<enums::PaymentMethodType>,
        callbacks: &mut ConnectorCallbackUrls,
    ) -> RouterResult<RetryRouterData> {
        let mut router_data: RetryRouterData =
            Box::pin(payments::transformers::construct_payment_router_data(
                state,
                self.clone(),
                connector_id,
                processor,
                profile,
                mca,
                recipient,
                header,
                payment_method,
                payment_method_type,
                callbacks,
            ))
            .await?;
        if let Ok(types::PaymentsResponseData::TransactionResponse {
            connector_response_reference_id,
            ..
        }) = &mut router_data.response
        {
            connector_response_reference_id
                .clone_from(&self.payment_attempt.connector_response_reference_id);
        }
        Ok(router_data)
    }
}

#[async_trait]
impl Feature<AuthorizeRetry, PaymentsAuthorizeRetryData> for RetryRouterData {
    async fn add_access_token<'a>(
        &self,
        state: &SessionState,
        connector: &api::ConnectorData,
        _processor: &domain::Processor,
        creds_identifier: Option<&str>,
        context: &RouterGatewayContext,
    ) -> RouterResult<types::AddAccessTokenResult> {
        // Santander's Pix Automático token is selected by payment method type.
        access_token::add_access_token(state, connector, self, creds_identifier, context, None)
            .await
    }

    async fn build_flow_specific_connector_request(
        &mut self,
        state: &SessionState,
        connector: &api::ConnectorData,
        _action: CallConnectorAction,
    ) -> RouterResult<(Option<services::Request>, bool)> {
        let integration: services::BoxedPaymentConnectorIntegrationInterface<
            AuthorizeRetry,
            PaymentsAuthorizeRetryData,
            types::PaymentsResponseData,
        > = connector.connector.get_connector_integration();
        let request = integration
            .build_request(self, &state.conf.connectors)
            .to_payment_failed_response()?;
        Ok((request, true))
    }

    async fn decide_flows<'a>(
        self,
        state: &SessionState,
        connector: &api::ConnectorData,
        action: CallConnectorAction,
        request: Option<services::Request>,
        _profile: &domain::Profile,
        _header_payload: HeaderPayload,
        return_raw_response: Option<bool>,
        _context: RouterGatewayContext,
    ) -> RouterResult<Self> {
        let integration: services::BoxedPaymentConnectorIntegrationInterface<
            AuthorizeRetry,
            PaymentsAuthorizeRetryData,
            types::PaymentsResponseData,
        > = connector.connector.get_connector_integration();

        match services::execute_connector_processing_step(
            state,
            integration,
            &self,
            action,
            request,
            return_raw_response,
        )
        .await
        {
            Ok(mut result) => {
                if let Err(error) = &mut result.response {
                    if matches!(error.status_code, 408 | 409 | 500..=599) {
                        error.attempt_status = Some(enums::AttemptStatus::Pending);
                    }
                    error.connector_transaction_id = Some(self.request.connector_transaction_id);
                }
                Ok(result)
            }
            Err(error) => {
                // The connector may have accepted the POST before the response was lost.
                logger::warn!(
                    ?error,
                    "Native retry outcome is uncertain; leaving attempt pending"
                );
                Ok(self)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::core::payments) async fn retry_after_psync<F, FData>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    data: &mut PaymentData<F>,
    sync: &types::RouterData<F, FData, types::PaymentsResponseData>,
    current_flow: &CurrentFlowInfo,
    connector: &api::ConnectorData,
    mca: &helpers::MerchantConnectorAccountType,
    profile: &domain::Profile,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    validate: &operations::ValidateResult,
    customer: Option<&domain::Customer>,
    schedule_time: Option<time::PrimitiveDateTime>,
    locale: &Option<String>,
) -> RouterResult<Option<(Option<u16>, Option<u128>)>>
where
    F: Clone + Send + Sync,
    FData: Clone + Send + Sync,
{
    let CurrentFlowInfo::Psync { .. } = current_flow else {
        return Ok(None);
    };
    let source = &data.payment_attempt;
    // Expanded attempts were loaded before PSync wrote its result.
    if let Some(attempts) = &mut data.attempts {
        if let Some(attempt) = attempts
            .iter_mut()
            .find(|attempt| attempt.attempt_id == source.attempt_id)
        {
            *attempt = source.clone();
        } else {
            attempts.push(source.clone());
        }
    }

    if source.status != enums::AttemptStatus::Failure
        || sync.response.is_ok()
        || data.previous_db_records.0.status.is_terminal_status()
        || data.payment_intent.active_attempt.get_id() != source.attempt_id
        || data.creds_identifier.is_some()
        || source.connector.as_deref() != Some(connector.connector.id())
        || source.merchant_connector_id.is_none()
        || source.merchant_connector_id != data.previous_db_records.0.merchant_connector_id
        || source.merchant_connector_id != mca.get_mca_id()
        || mca.is_disabled()
    {
        return Ok(None);
    }

    let Some(transaction_id) = source.get_connector_payment_id() else {
        return Ok(None);
    };
    if data.previous_db_records.0.get_connector_payment_id() != Some(transaction_id) {
        return Ok(None);
    }
    let Some(attempt_count) = data.payment_intent.attempt_count.checked_add(1) else {
        return Ok(None);
    };
    if !connector
        .connector
        .should_do_gsm_retry(current_flow, attempt_count)
    {
        return Ok(None);
    }

    if !super::config_should_call_gsm(state, dimensions, profile, customer.map(|c| c.get_id()))
        .await
        || super::get_gsm_decision(super::get_gsm(state, sync, None).await?)
            != enums::GsmDecision::Retry
    {
        return Ok(None);
    }

    let mut connector = connector.clone();
    connector
        .merchant_connector_id
        .clone_from(&source.merchant_connector_id);
    crate::routes::metrics::AUTO_RETRY_PAYMENT_COUNT.add(1, &[]);
    let mut retry_data = data.clone().change_flow::<AuthorizeRetry>();
    let mut attempt = source.clone();
    let now = common_utils::date_time::now();
    attempt.attempt_id = attempt.payment_id.get_attempt_id(attempt_count);
    attempt.status = enums::AttemptStatus::Pending;
    attempt.retry_type = Some(enums::RetryType::AutoRetry);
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
    attempt.connector_transaction_id = Some(transaction_id.to_owned());
    attempt.connector_metadata = None;
    retry_data.payment_attempt = attempt;
    retry_data.previous_db_records = (source.clone(), data.payment_intent.clone());

    let operation: BoxedOperation<
        '_,
        AuthorizeRetry,
        api::PaymentsRequest,
        PaymentData<AuthorizeRetry>,
    > = Box::new(PaymentConfirm);
    let processor = platform.get_processor();
    let mut router_data = retry_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            processor,
            profile,
            mca,
            None,
            None,
            None,
            None,
        )
        .await?;
    // Save the requested date before the POST so an ambiguous outcome can be reconciled.
    let attempt_metadata = connector
        .connector
        .get_native_retry_attempt_metadata(&router_data.request);
    retry_data
        .payment_attempt
        .connector_metadata
        .clone_from(&attempt_metadata);
    if let Ok(types::PaymentsResponseData::TransactionResponse {
        connector_metadata, ..
    }) = &mut router_data.response
    {
        *connector_metadata = attempt_metadata;
    }
    let context = RouterGatewayContext::direct(
        processor.clone(),
        mca.clone(),
        profile.merchant_id.clone(),
        profile.get_id().clone(),
        None,
    );
    let prepared = payments::call_connector_service(
        state,
        processor,
        platform.get_initiator(),
        profile,
        connector.clone(),
        &operation,
        &mut retry_data,
        customer.and_then(|customer| customer.connector_customer.as_ref()),
        CallConnectorAction::Trigger,
        validate,
        None,
        true,
        mca.clone(),
        router_data,
        TokenizationAction::SkipConnectorTokenization,
        context,
    )
    .await;
    let (_, prepared) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            logger::warn!(?error, "Could not prepare the native retry request");
            return Ok(None);
        }
    };
    if !prepared.should_continue_further {
        return Ok(None);
    }
    let dimensions = dimensions.without_profile_id();
    let (result, _) = payments::complete_connector_service(
        state,
        processor,
        &operation,
        &mut retry_data,
        profile,
        None,
        &connector,
        CallConnectorAction::Trigger,
        mca.clone(),
        req_state,
        HeaderPayload::default(),
        None,
        prepared,
        &dimensions,
    )
    .await?;
    if let Err(error) = helpers::add_domain_task_to_pt(
        &PaymentConfirm,
        state,
        &retry_data.payment_attempt,
        false,
        schedule_time,
    )
    .await
    {
        logger::warn!(?error, "Could not add payment sync for native retry");
    }

    let connector_metrics = (result.connector_http_status_code, result.external_latency);
    let retry_data = payment_response_update_tracker(
        state,
        retry_data,
        result,
        processor,
        platform.get_provider(),
        customer,
        locale,
        #[cfg(feature = "dynamic_routing")]
        Vec::new(),
        #[cfg(feature = "dynamic_routing")]
        profile,
        #[cfg(feature = "dynamic_routing")]
        &dimensions,
    )
    .await?;
    data.payment_intent = retry_data.payment_intent;
    data.payment_attempt = retry_data.payment_attempt;
    if let Some(attempts) = &mut data.attempts {
        attempts.push(data.payment_attempt.clone());
    }
    Ok(Some(connector_metrics))
}
