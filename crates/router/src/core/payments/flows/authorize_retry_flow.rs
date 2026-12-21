use async_trait::async_trait;
use hyperswitch_domain_models::{
    payments::HeaderPayload, router_flow_types::payments::AuthorizeRetry,
    router_request_types::PaymentsAuthorizeRetryData,
};
use router_env::logger;

use crate::{
    core::{
        errors::{ConnectorErrorExt, RouterResult},
        payments::{
            self, access_token,
            callback_urls::ConnectorCallbackUrls,
            flows::{ConstructFlowSpecificData, Feature},
            gateway::context::RouterGatewayContext,
            helpers, CallConnectorAction, PaymentData,
        },
    },
    routes::SessionState,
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
            connector_metadata,
            ..
        }) = &mut router_data.response
        {
            connector_response_reference_id
                .clone_from(&self.payment_attempt.connector_response_reference_id);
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
        action: CallConnectorAction,
    ) -> RouterResult<(Option<services::Request>, bool)> {
        let request = match action {
            CallConnectorAction::Trigger => {
                let integration: services::BoxedPaymentConnectorIntegrationInterface<
                    AuthorizeRetry,
                    PaymentsAuthorizeRetryData,
                    types::PaymentsResponseData,
                > = connector.connector.get_connector_integration();
                integration
                    .build_request(self, &state.conf.connectors)
                    .to_payment_failed_response()?
            }
            _ => None,
        };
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
