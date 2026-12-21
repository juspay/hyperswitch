use async_trait::async_trait;
use hyperswitch_domain_models::{
    payments::HeaderPayload,
    router_flow_types::payments::AuthorizeRetry,
    router_request_types::{CurrentFlowInfo, PaymentsAuthorizeRetryData},
};
use hyperswitch_interfaces::api::{ConnectorCommon, ConnectorSpecifications};
use router_env::logger;

use super::{config_should_call_gsm, get_gsm, get_gsm_decision};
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
            operations::payment_retry::PaymentRetry,
            CallConnectorAction, PaymentData,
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
        if let Ok(types::PaymentsResponseData::TransactionResponse {
            connector_metadata, ..
        }) = &mut router_data.response
        {
            connector_metadata.clone_from(&self.payment_attempt.connector_metadata);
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
        // Resolve the access token using the connector and payment method configuration.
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

/// Checks retry eligibility after PSync persistence using the pre-sync attempt snapshot.
pub(super) fn is_native_retry_eligible<F, FData>(
    data: &PaymentData<F>,
    sync: &types::RouterData<F, FData, types::PaymentsResponseData>,
    current_flow: &CurrentFlowInfo,
    connector: &api::ConnectorData,
    mca: &helpers::MerchantConnectorAccountType,
) -> bool
where
    F: Clone,
{
    let source = &data.payment_attempt;
    let previous_attempt = &data.previous_db_records.0;

    let is_failed_active_attempt = matches!(current_flow, CurrentFlowInfo::Psync { .. })
        && source.status == enums::AttemptStatus::Failure
        && sync.response.is_err()
        && !previous_attempt.status.is_terminal_status()
        && data.payment_intent.active_attempt.get_id() == source.attempt_id;

    let is_same_connector_account = data.creds_identifier.is_none()
        && source.connector.as_deref() == Some(connector.connector.id())
        && source.merchant_connector_id.is_some()
        && source.merchant_connector_id == previous_attempt.merchant_connector_id
        && source.merchant_connector_id == mca.get_mca_id()
        && !mca.is_disabled();

    let has_original_transaction_id =
        source
            .get_connector_payment_id()
            .is_some_and(|transaction_id| {
                previous_attempt.get_connector_payment_id() == Some(transaction_id)
            });

    is_failed_active_attempt
        && is_same_connector_account
        && has_original_transaction_id
        && data
            .payment_intent
            .attempt_count
            .checked_add(1)
            .is_some_and(|attempt_count| {
                connector
                    .connector
                    .should_do_gsm_retry(current_flow, attempt_count)
            })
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
    customer: Option<&domain::Customer>,
    header_payload: HeaderPayload,
) -> RouterResult<Option<(Option<u16>, Option<u128>)>>
where
    F: Clone + Send + Sync,
    FData: Clone + Send + Sync,
{
    match current_flow {
        CurrentFlowInfo::Psync { .. } => {
            let source = &data.payment_attempt;
            // Expanded attempts were loaded before PSync wrote its result.
            match &mut data.attempts {
                Some(attempts) => match attempts
                    .iter_mut()
                    .find(|attempt| attempt.attempt_id == source.attempt_id)
                {
                    Some(attempt) => *attempt = source.clone(),
                    None => attempts.push(source.clone()),
                },
                None => {}
            }

            let is_eligible = is_native_retry_eligible(data, sync, current_flow, connector, mca);

            let customer_id = customer.map(|customer| customer.get_id());
            let should_retry = is_eligible
                && dimensions
                    .with_connector(connector.connector_name)
                    .get_native_mit_retry_enabled(
                        state.store.as_ref(),
                        state.superposition_service.as_ref(),
                        customer_id,
                    )
                    .await
                && config_should_call_gsm(state, dimensions, profile, customer_id).await
                && get_gsm_decision(get_gsm(state, sync, None).await?) == enums::GsmDecision::Retry;

            match should_retry {
                true => {
                    crate::routes::metrics::AUTO_RETRY_PAYMENT_COUNT.add(1, &[]);
                    let request = api::PaymentsRetrieveRequest {
                        resource_id: api::PaymentIdType::PaymentAttemptId(
                            source.attempt_id.clone(),
                        ),
                        merchant_id: Some(platform.get_processor().get_account().get_id().clone()),
                        force_sync: true,
                        expand_attempts: data.attempts.as_ref().map(|_| true),
                        ..Default::default()
                    };
                    // The outer webhook/PSync execution already holds the payment lock. Enter core directly
                    // so validation, attempt activation and response persistence use the normal lifecycle.
                    let (retry_data, _, status_code, latency) =
                        Box::pin(payments::payments_operation_core::<
                            AuthorizeRetry,
                            _,
                            _,
                            PaymentsAuthorizeRetryData,
                            PaymentData<AuthorizeRetry>,
                        >(
                            state,
                            req_state,
                            platform,
                            Some(profile.get_id().clone()),
                            PaymentRetry,
                            request,
                            CallConnectorAction::Trigger,
                            None,
                            services::AuthFlow::Merchant,
                            None,
                            header_payload,
                            &dimensions.without_profile_id(),
                            None,
                        ))
                        .await?;
                    data.payment_intent = retry_data.payment_intent;
                    data.payment_attempt = retry_data.payment_attempt;
                    data.attempts = retry_data.attempts.or(data.attempts.take());
                    match &mut data.attempts {
                        Some(attempts) => match attempts
                            .iter_mut()
                            .find(|attempt| attempt.attempt_id == data.payment_attempt.attempt_id)
                        {
                            Some(attempt) => *attempt = data.payment_attempt.clone(),
                            None => attempts.push(data.payment_attempt.clone()),
                        },
                        None => {}
                    }
                    Ok(Some((status_code, latency)))
                }
                false => Ok(None),
            }
        }
        _ => Ok(None),
    }
}
