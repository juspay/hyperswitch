use std::str::FromStr;

use async_trait::async_trait;
use common_enums::{CallConnectorAction, ExecutionPath};
use common_utils::{errors::CustomResult, id_type, request::Request, ucs_types};
use error_stack::ResultExt;
use hyperswitch_domain_models::{router_data::RouterData, router_flow_types as domain};
use hyperswitch_interfaces::{
    api::gateway as payment_gateway,
    connector_integration_interface::{BoxedConnectorIntegrationInterface, RouterDataConversion},
    errors::ConnectorError,
};
use unified_connector_service_client::payments as payments_grpc;

use crate::{
    core::{
        payments::gateway::context::RouterGatewayContext,
        unified_connector_service::{
            self, handle_unified_connector_service_response_for_payment_create_order,
        },
    },
    routes::SessionState,
    services::logger,
    types::{self, transformers::ForeignTryFrom},
};

// =============================================================================
// PaymentGateway Implementation for domain::CreateOrder
// =============================================================================

/// TrustPay's HS-native connector transformer builds wallet (Apple/Google Pay) CreateOrder
/// responses via the same helper it uses for the PreProcessing flow, so it always returns
/// `PreProcessingResponse`, never `PaymentsCreateOrderResponse`. Mirror that here so the UCS
/// shadow response matches HS's real response shape for trustpay specifically; every other
/// connector keeps the generic `PaymentsCreateOrderResponse` mapping.
fn apply_connector_native_response_shape(
    connector: &str,
    response: types::PaymentsResponseData,
) -> types::PaymentsResponseData {
    match (connector, response) {
        (
            "trustpay",
            types::PaymentsResponseData::PaymentsCreateOrderResponse {
                order_id,
                session_token,
            },
        ) => types::PaymentsResponseData::PreProcessingResponse {
            pre_processing_id: types::PreprocessingResponseId::ConnectorTransactionId(order_id),
            connector_metadata: None,
            session_token,
            connector_response_reference_id: None,
        },
        (_, response) => response,
    }
}

/// Implementation of PaymentGateway for api::CreateOrder flow
#[async_trait]
impl<RCD>
    payment_gateway::PaymentGateway<
        SessionState,
        RCD,
        Self,
        types::CreateOrderRequestData,
        types::PaymentsResponseData,
        RouterGatewayContext,
    > for domain::CreateOrder
where
    RCD: Clone
        + Send
        + Sync
        + 'static
        + RouterDataConversion<Self, types::CreateOrderRequestData, types::PaymentsResponseData>,
{
    async fn execute(
        self: Box<Self>,
        state: &SessionState,
        _connector_integration: BoxedConnectorIntegrationInterface<
            Self,
            RCD,
            types::CreateOrderRequestData,
            types::PaymentsResponseData,
        >,
        router_data: &RouterData<Self, types::CreateOrderRequestData, types::PaymentsResponseData>,
        _call_connector_action: CallConnectorAction,
        _connector_request: Option<Request>,
        _return_raw_connector_response: Option<bool>,
        context: RouterGatewayContext,
    ) -> CustomResult<
        RouterData<Self, types::CreateOrderRequestData, types::PaymentsResponseData>,
        ConnectorError,
    > {
        let rollout_settings = context.rollout_settings();
        let merchant_connector_account = context.merchant_connector_account;
        let processor = &context.processor;
        let lineage_ids = context.lineage_ids;
        let header_payload = context.header_payload;
        let client = state
            .grpc_client
            .unified_connector_service_client
            .clone()
            .ok_or(ConnectorError::RequestEncodingFailed)
            .attach_printable("Failed to fetch Unified Connector Service client")?;

        let create_order_request =
            payments_grpc::PaymentServiceCreateOrderRequest::foreign_try_from(router_data)
                .change_context(ConnectorError::RequestEncodingFailed)
                .attach_printable("Failed to construct Payment Create Order Request")?;

        let connector_auth_metadata =
            unified_connector_service::build_unified_connector_service_auth_metadata(
                merchant_connector_account,
                processor.get_account().get_id(),
                router_data.connector.clone(),
                None,
            )
            .change_context(ConnectorError::RequestEncodingFailed)
            .attach_printable("Failed to construct request metadata")?;
        let merchant_reference_id = unified_connector_service::parse_merchant_reference_id(
            header_payload
                .x_reference_id
                .as_deref()
                .unwrap_or(router_data.payment_id.as_str()),
        )
        .map(ucs_types::UcsReferenceId::Payment);

        let resource_id = id_type::PaymentResourceId::from_str(router_data.attempt_id.as_str())
            .inspect_err(
                |err| logger::warn!(error=?err, "Invalid Payment AttemptId for UCS resource id"),
            )
            .ok()
            .map(ucs_types::UcsResourceId::PaymentAttempt);

        let header_payload = state
            .get_grpc_headers_ucs(rollout_settings.execution_mode)
            .payment_method(Some(router_data.payment_method))
            .payment_method_type(router_data.payment_method_type)
            .external_vault_proxy_metadata(None)
            .merchant_reference_id(merchant_reference_id)
            .resource_id(resource_id)
            .lineage_ids(lineage_ids);
        Box::pin(unified_connector_service::ucs_logging_wrapper_granular(
            router_data.clone(),
            state,
            create_order_request,
            header_payload,
            rollout_settings,
            |mut router_data, create_order_request, grpc_headers| async move {
                let response = match Box::pin(client.payment_create_order(
                    create_order_request,
                    connector_auth_metadata,
                    grpc_headers,
                ))
                .await
                {
                    Ok(response) => response,
                    // UCS connector errors are handled by the wrapper — see `ucs_logging_wrapper_granular`.
                    Err(report) => {
                        return Err(report.attach_printable("Failed to create order"));
                    }
                };

                let create_order_response = response.into_inner();

                let (router_data_response, status_code) =
                    handle_unified_connector_service_response_for_payment_create_order(
                        create_order_response.clone(),
                        router_data.status,
                    )
                    .attach_printable("Failed to deserialize UCS response")?;

                let router_data_response = match router_data_response {
                    Ok((response, status)) => {
                        router_data.status = status;
                        let response = apply_connector_native_response_shape(
                            router_data.connector.as_str(),
                            response,
                        );
                        Ok(response)
                    }
                    Err(err) => {
                        logger::debug!("Error in UCS router data response");
                        if let Some(attempt_status) = err.attempt_status {
                            router_data.status = attempt_status;
                        }
                        Err(err)
                    }
                };

                router_data.response = router_data_response;
                router_data.connector_http_status_code = Some(status_code);
                Ok((router_data, (), create_order_response))
            },
        ))
        .await
        .map(|(router_data, _)| router_data)
        .map_err(payment_gateway::convert_ucs_error_to_connector_error)
    }
}

/// Implementation of FlowGateway for api::CreateOrder
///
/// This allows the flow to provide its specific gateway based on execution path
impl<RCD>
    payment_gateway::FlowGateway<
        SessionState,
        RCD,
        types::CreateOrderRequestData,
        types::PaymentsResponseData,
        RouterGatewayContext,
    > for domain::CreateOrder
where
    RCD: Clone
        + Send
        + Sync
        + 'static
        + RouterDataConversion<Self, types::CreateOrderRequestData, types::PaymentsResponseData>,
{
    fn get_gateway(
        execution_path: ExecutionPath,
    ) -> Box<
        dyn payment_gateway::PaymentGateway<
            SessionState,
            RCD,
            Self,
            types::CreateOrderRequestData,
            types::PaymentsResponseData,
            RouterGatewayContext,
        >,
    > {
        match execution_path {
            ExecutionPath::Direct => Box::new(payment_gateway::DirectGateway),
            ExecutionPath::UnifiedConnectorService
            | ExecutionPath::ShadowUnifiedConnectorService => Box::new(Self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trustpay_create_order_response_is_remapped_to_preprocessing_response() {
        let response = types::PaymentsResponseData::PaymentsCreateOrderResponse {
            order_id: "instance-123".to_string(),
            session_token: None,
        };

        let remapped = apply_connector_native_response_shape("trustpay", response);

        match remapped {
            types::PaymentsResponseData::PreProcessingResponse {
                pre_processing_id,
                session_token,
                connector_metadata,
                connector_response_reference_id,
            } => {
                assert_eq!(
                    pre_processing_id.get_string_repr().as_str(),
                    "instance-123",
                    "order_id must be preserved as the pre_processing_id"
                );
                assert!(session_token.is_none());
                assert!(connector_metadata.is_none());
                assert!(connector_response_reference_id.is_none());
            }
            other => panic!("expected PreProcessingResponse, got {other:?}"),
        }
    }

    #[test]
    fn other_connectors_keep_the_generic_create_order_response() {
        let response = types::PaymentsResponseData::PaymentsCreateOrderResponse {
            order_id: "order-456".to_string(),
            session_token: None,
        };

        let remapped = apply_connector_native_response_shape("razorpay", response.clone());

        match remapped {
            types::PaymentsResponseData::PaymentsCreateOrderResponse { order_id, .. } => {
                assert_eq!(order_id, "order-456");
            }
            other => panic!(
                "expected PaymentsCreateOrderResponse to pass through unchanged, got {other:?}"
            ),
        }
    }
}
