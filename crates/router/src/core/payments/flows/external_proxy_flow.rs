use std::str::FromStr;

use async_trait::async_trait;
use common_enums as enums;
use common_utils::{id_type, ucs_types};
use error_stack::ResultExt;
use external_services::grpc_client;
#[cfg(feature = "v2")]
use hyperswitch_domain_models::payments::PaymentConfirmData;
use hyperswitch_domain_models::{
    errors::api_error_response::ApiErrorResponse, payments as domain_payments,
};
use hyperswitch_masking::ExposeInterface;
use unified_connector_service_client::payments as payments_grpc;

use super::{ConstructFlowSpecificData, Feature};
use crate::{
    core::{
        errors::{ConnectorErrorExt, RouterResult},
        payments::{
            self, access_token, callback_urls::ConnectorCallbackUrls, customers, gateway,
            gateway::context as gateway_context, helpers, session_token, tokenization,
            transformers, PaymentData,
        },
        unified_connector_service::{self, ucs_logging_wrapper},
    },
    logger,
    routes::{metrics, SessionState},
    services::{self, api::ConnectorValidation},
    types::{self, api, domain, transformers::ForeignTryFrom},
};

#[cfg(feature = "v1")]
#[async_trait]
impl
    ConstructFlowSpecificData<
        api::ExternalVaultProxy,
        types::ExternalVaultProxyPaymentsData,
        types::PaymentsResponseData,
    > for PaymentData<api::ExternalVaultProxy>
{
    async fn construct_router_data<'a>(
        &self,
        state: &SessionState,
        connector_id: &str,
        processor: &domain::Processor,
        _business_profile: &domain::Profile,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
        merchant_recipient_data: Option<types::MerchantRecipientData>,
        header_payload: Option<domain_payments::HeaderPayload>,
        _payment_method: Option<common_enums::enums::PaymentMethod>,
        _payment_method_type: Option<common_enums::enums::PaymentMethodType>,
        connector_callback_urls: &mut ConnectorCallbackUrls,
    ) -> RouterResult<
        types::RouterData<
            api::ExternalVaultProxy,
            types::ExternalVaultProxyPaymentsData,
            types::PaymentsResponseData,
        >,
    > {
        Box::pin(
            transformers::construct_external_vault_proxy_payment_router_data_v1(
                state,
                self.clone(),
                connector_id,
                processor,
                merchant_connector_account,
                merchant_recipient_data,
                header_payload,
                connector_callback_urls,
            ),
        )
        .await
    }
}

#[cfg(feature = "v2")]
#[async_trait]
impl
    ConstructFlowSpecificData<
        api::ExternalVaultProxy,
        types::ExternalVaultProxyPaymentsData,
        types::PaymentsResponseData,
    > for PaymentConfirmData<api::ExternalVaultProxy>
{
    async fn construct_router_data<'a>(
        &self,
        state: &SessionState,
        connector_id: &str,
        processor: &domain::Processor,
        customer: &Option<domain::Customer>,
        merchant_connector_account: &domain::MerchantConnectorAccountTypeDetails,
        merchant_recipient_data: Option<types::MerchantRecipientData>,
        header_payload: Option<domain_payments::HeaderPayload>,
        connector_callback_urls: &mut ConnectorCallbackUrls,
    ) -> RouterResult<
        types::RouterData<
            api::ExternalVaultProxy,
            types::ExternalVaultProxyPaymentsData,
            types::PaymentsResponseData,
        >,
    > {
        Box::pin(
            transformers::construct_external_vault_proxy_payment_router_data(
                state,
                self.clone(),
                connector_id,
                processor,
                customer,
                merchant_connector_account,
                merchant_recipient_data,
                header_payload,
                connector_callback_urls,
            ),
        )
        .await
    }
}

#[async_trait]
impl Feature<api::ExternalVaultProxy, types::ExternalVaultProxyPaymentsData>
    for types::ExternalVaultProxyPaymentsRouterData
{
    async fn decide_flows<'a>(
        mut self,
        state: &SessionState,
        connector: &api::ConnectorData,
        call_connector_action: payments::CallConnectorAction,
        connector_request: Option<services::Request>,
        _business_profile: &domain::Profile,
        _header_payload: domain_payments::HeaderPayload,
        return_raw_connector_response: Option<bool>,
        _gateway_context: gateway_context::RouterGatewayContext,
    ) -> RouterResult<Self> {
        let connector_integration: services::BoxedPaymentConnectorIntegrationInterface<
            api::ExternalVaultProxy,
            types::ExternalVaultProxyPaymentsData,
            types::PaymentsResponseData,
        > = connector.connector.get_connector_integration();

        logger::debug!(auth_type=?self.auth_type);
        let mut auth_router_data = services::execute_connector_processing_step(
            state,
            connector_integration,
            &self,
            call_connector_action.clone(),
            connector_request,
            return_raw_connector_response,
        )
        .await
        .to_payment_failed_response()?;

        // External vault proxy doesn't use integrity checks
        auth_router_data.integrity_check = Ok(());
        metrics::PAYMENT_COUNT.add(1, &[]);

        Ok(auth_router_data)
    }

    async fn add_access_token<'a>(
        &self,
        state: &SessionState,
        connector: &api::ConnectorData,
        _processor: &domain::Processor,
        creds_identifier: Option<&str>,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<types::AddAccessTokenResult> {
        Box::pin(access_token::add_access_token(
            state,
            connector,
            self,
            creds_identifier,
            gateway_context,
            None,
        ))
        .await
    }

    async fn add_session_token<'a>(
        &mut self,
        state: &SessionState,
        connector: &api::ConnectorData,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<()>
    where
        Self: Sized,
    {
        self.session_token = session_token::add_session_token_if_needed(
            self,
            state,
            connector,
            gateway_context,
            None,
        )
        .await?;
        Ok(())
    }

    async fn add_payment_method_token<'a>(
        &mut self,
        state: &SessionState,
        connector: &api::ConnectorData,
        tokenization_action: &payments::TokenizationAction,
        should_continue_payment: bool,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<types::PaymentMethodTokenResult> {
        let request = self.request.clone();
        tokenization::add_payment_method_token(
            state,
            connector,
            tokenization_action,
            self,
            types::PaymentMethodTokenizationData::try_from(request)?,
            should_continue_payment,
            gateway_context,
        )
        .await
    }

    async fn create_connector_customer<'a>(
        &self,
        state: &SessionState,
        connector: &api::ConnectorData,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<Option<String>> {
        customers::create_connector_customer(
            state,
            connector,
            self,
            types::ConnectorCustomerData::try_from(self)?,
            gateway_context,
        )
        .await
    }

    async fn build_flow_specific_connector_request(
        &mut self,
        state: &SessionState,
        connector: &api::ConnectorData,
        call_connector_action: payments::CallConnectorAction,
    ) -> RouterResult<(Option<services::Request>, bool)> {
        match call_connector_action {
            payments::CallConnectorAction::Trigger => {
                connector
                    .connector
                    .validate_connector_against_payment_request(
                        self.request.capture_method,
                        self.payment_method,
                        self.request.payment_method_type,
                    )
                    .to_payment_failed_response()?;

                // Check if the connector supports mandate payment
                // if the payment_method_type does not support mandate for the given connector, downgrade the setup future usage to on session
                if self.request.setup_future_usage
                    == Some(diesel_models::enums::FutureUsage::OffSession)
                    && !self
                        .request
                        .payment_method_type
                        .and_then(|payment_method_type| {
                            state
                                .conf
                                .mandates
                                .supported_payment_methods
                                .0
                                .get(&enums::PaymentMethod::from(payment_method_type))
                                .and_then(|supported_pm_for_mandates| {
                                    supported_pm_for_mandates.0.get(&payment_method_type).map(
                                        |supported_connector_for_mandates| {
                                            supported_connector_for_mandates
                                                .connector_list
                                                .contains(&connector.connector_name)
                                        },
                                    )
                                })
                        })
                        .unwrap_or(false)
                {
                    // downgrade the setup future usage to on session
                    self.request.setup_future_usage =
                        Some(diesel_models::enums::FutureUsage::OnSession);
                };

                // External vault proxy doesn't use regular payment method validation
                // Skip mandate payment validation for external vault proxy

                let connector_integration: services::BoxedPaymentConnectorIntegrationInterface<
                    api::ExternalVaultProxy,
                    types::ExternalVaultProxyPaymentsData,
                    types::PaymentsResponseData,
                > = connector.connector.get_connector_integration();

                metrics::EXECUTE_PRETASK_COUNT.add(
                    1,
                    router_env::metric_attributes!(
                        ("connector", connector.connector_name.to_string()),
                        ("flow", format!("{:?}", api::ExternalVaultProxy)),
                    ),
                );

                logger::debug!(completed_pre_tasks=?true);

                // External vault proxy always proceeds
                Ok((
                    connector_integration
                        .build_request(self, &state.conf.connectors)
                        .to_payment_failed_response()?,
                    true,
                ))
            }
            _ => Ok((None, true)),
        }
    }

    async fn create_order_at_connector(
        &mut self,
        state: &SessionState,
        connector: &api::ConnectorData,
        should_continue_payment: bool,
        gateway_context: &gateway_context::RouterGatewayContext,
    ) -> RouterResult<Option<types::CreateOrderResult>> {
        if connector
            .connector_name
            .requires_order_creation_before_payment(self.payment_method)
            && should_continue_payment
        {
            let connector_integration: services::BoxedPaymentConnectorIntegrationInterface<
                api::CreateOrder,
                types::CreateOrderRequestData,
                types::PaymentsResponseData,
            > = connector.connector.get_connector_integration();

            let request_data = types::CreateOrderRequestData::try_from(self.request.clone())?;

            let response_data: Result<types::PaymentsResponseData, types::ErrorResponse> =
                Err(types::ErrorResponse::default());

            let createorder_router_data =
                helpers::router_data_type_conversion::<_, api::CreateOrder, _, _, _, _>(
                    self.clone(),
                    request_data,
                    response_data,
                );

            let resp = gateway::execute_payment_gateway(
                state,
                connector_integration,
                &createorder_router_data,
                payments::CallConnectorAction::Trigger,
                None,
                None,
                gateway_context.clone(),
            )
            .await
            .to_payment_failed_response()?;

            let create_order_resp = match resp.response {
                Ok(res) => {
                    if let types::PaymentsResponseData::PaymentsCreateOrderResponse {
                        order_id,
                        ..
                    } = res
                    {
                        Ok(order_id)
                    } else {
                        Err(error_stack::report!(ApiErrorResponse::InternalServerError)
                            .attach_printable(format!(
                                "Unexpected response format from connector: {res:?}",
                            )))?
                    }
                }
                Err(error) => Err(error),
            };

            Ok(Some(types::CreateOrderResult {
                create_order_result: create_order_resp,
                should_continue_further: should_continue_payment,
            }))
        } else {
            // If the connector does not require order creation, return None
            Ok(None)
        }
    }

    fn update_router_data_with_create_order_response(
        &mut self,
        create_order_result: types::CreateOrderResult,
    ) {
        match create_order_result.create_order_result {
            Ok(order_id) => {
                self.request.order_id = Some(order_id.clone()); // ? why this is assigned here and ucs also wants this to populate data
            }
            Err(_err) => (),
        }
    }

    #[cfg(feature = "v2")]
    async fn call_unified_connector_service_with_external_vault_proxy<'a>(
        &mut self,
        state: &SessionState,
        header_payload: &domain_payments::HeaderPayload,
        lineage_ids: grpc_client::LineageIds,
        merchant_connector_account: domain::MerchantConnectorAccountTypeDetails,
        external_vault_merchant_connector_account: domain::MerchantConnectorAccountTypeDetails,
        processor: &domain::Processor,
        rollout_settings: unified_connector_service::kill_switch::RolloutSettings,
        return_raw_connector_response: Option<bool>,
    ) -> RouterResult<()> {
        let client = state
            .grpc_client
            .unified_connector_service_client
            .clone()
            .ok_or(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to fetch Unified Connector Service client")?;

        let payment_authorize_request =
            payments_grpc::PaymentServiceAuthorizeRequest::foreign_try_from(&*self)
                .change_context(ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to construct Payment Authorize Request")?;

        let connector_auth_metadata =
            unified_connector_service::build_unified_connector_service_auth_metadata(
                merchant_connector_account,
                processor.get_account().get_id(),
                self.connector.clone(),
                None,
            )
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to construct request metadata")?;

        let external_vault_proxy_metadata =
            unified_connector_service::build_unified_connector_service_external_vault_proxy_metadata(
                external_vault_merchant_connector_account,
                &state.conf.connectors,
                &state.conf.proxy,
            )
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to construct external vault proxy metadata")?;
        let merchant_reference_id = unified_connector_service::parse_merchant_reference_id(
            header_payload
                .x_reference_id
                .as_deref()
                .unwrap_or(self.payment_id.as_str()),
        )
        .map(ucs_types::UcsReferenceId::Payment);
        let resource_id = id_type::PaymentResourceId::from_str(self.attempt_id.as_str())
            .inspect_err(
                |err| logger::warn!(error=?err, "Invalid Payment AttemptId for UCS resource id"),
            )
            .ok()
            .map(ucs_types::UcsResourceId::PaymentAttempt);

        let headers_builder = state
            .get_grpc_headers_ucs(rollout_settings.execution_mode)
            .payment_method(Some(self.payment_method))
            .payment_method_type(self.payment_method_type)
            .external_vault_proxy_metadata(Some(external_vault_proxy_metadata))
            .merchant_reference_id(merchant_reference_id)
            .resource_id(resource_id)
            .lineage_ids(lineage_ids);
        let (updated_router_data, _) = Box::pin(ucs_logging_wrapper(
            self.clone(),
            state,
            payment_authorize_request.clone(),
            headers_builder,
            rollout_settings,
            |mut router_data, payment_authorize_request, grpc_headers| async move {
                // UCS connector errors are handled by the wrapper — see `ucs_logging_wrapper`.
                let response = Box::pin(client
                    .payment_authorize(
                        payment_authorize_request,
                        connector_auth_metadata,
                        grpc_headers,
                    ))
                    .await
                    .attach_printable("Failed to authorize payment")?;

                let payment_authorize_response = response.into_inner();

                let ucs_data =
                    unified_connector_service::handle_unified_connector_service_response_for_payment_authorize(
                        payment_authorize_response.clone(),
                        router_data.status,
                    )
                    .attach_printable("Failed to deserialize UCS response")?;

                let router_data_response = match ucs_data.router_data_response {
                    Ok((response, status)) => {
                        router_data.status = status;
                        Ok(response)
                    }
                    Err(err) => {
                        if let Some(attempt_status) = err.attempt_status {
                            router_data.status = attempt_status;
                        }
                        Err(err)
                    }
                };
                router_data.response = router_data_response;
                if return_raw_connector_response.unwrap_or(false) {
                    router_data.raw_connector_response = payment_authorize_response
                        .raw_connector_response
                        .clone()
                        .map(|raw_connector_response| raw_connector_response.expose().into());
                }
                router_data.connector_http_status_code = Some(ucs_data.status_code);

                Ok((router_data,(), payment_authorize_response))
            }
        )).await?;

        // Copy back the updated data
        *self = updated_router_data;
        Ok(())
    }

    #[cfg(feature = "v1")]
    async fn call_unified_connector_service_with_external_vault_proxy_v1<'a>(
        &mut self,
        state: &SessionState,
        header_payload: &domain_payments::HeaderPayload,
        lineage_ids: grpc_client::LineageIds,
        merchant_connector_account: &'a helpers::MerchantConnectorAccountType,
        external_vault_merchant_connector_account: &'a helpers::MerchantConnectorAccountType,
        processor: &domain::Processor,
        rollout_settings: unified_connector_service::kill_switch::RolloutSettings,
        return_raw_connector_response: Option<bool>,
    ) -> RouterResult<()> {
        let client = state
            .grpc_client
            .unified_connector_service_client
            .clone()
            .ok_or(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to fetch Unified Connector Service client")?;

        let connector_auth_metadata =
            unified_connector_service::build_unified_connector_service_auth_metadata(
                merchant_connector_account.clone(),
                processor.get_account().get_id(),
                self.connector.clone(),
                None,
            )
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to construct request metadata")?;

        let external_vault_proxy_metadata =
            unified_connector_service::build_unified_connector_service_external_vault_proxy_metadata_v1(
                external_vault_merchant_connector_account.clone(),
                &state.conf.connectors,
                &state.conf.proxy,
            )
            .change_context(ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to construct external vault proxy metadata")?;

        let merchant_reference_id = unified_connector_service::parse_merchant_reference_id(
            header_payload
                .x_reference_id
                .as_deref()
                .unwrap_or(self.payment_id.as_str()),
        )
        .map(ucs_types::UcsReferenceId::Payment);
        let resource_id = id_type::PaymentResourceId::from_str(self.attempt_id.as_str())
            .inspect_err(
                |err| logger::warn!(error=?err, "Invalid Payment AttemptId for UCS resource id"),
            )
            .ok()
            .map(ucs_types::UcsResourceId::PaymentAttempt);

        let headers_builder = state
            .get_grpc_headers_ucs(rollout_settings.execution_mode)
            .payment_method(Some(self.payment_method))
            .payment_method_type(self.payment_method_type)
            .external_vault_proxy_metadata(Some(external_vault_proxy_metadata))
            .merchant_reference_id(merchant_reference_id)
            .resource_id(resource_id)
            .lineage_ids(lineage_ids);

        let ucs_request = self.get_ucs_request()?;

        let (updated_router_data, _) = match ucs_request {
            ExternalVaultProxyUcsRequest::RecurringPaymentCharge(
                recurring_payment_charge_request,
            ) => {
                logger::info!(
                    "External vault proxy: detected MIT payment, calling UCS recurring_payment_charge endpoint"
                );

                Box::pin(ucs_logging_wrapper(
                    self.clone(),
                    state,
                    *recurring_payment_charge_request,
                    headers_builder,
                    rollout_settings,
                    |mut router_data, recurring_payment_charge_request, grpc_headers| async move {
                        let response = Box::pin(client.recurring_payment_charge(
                            recurring_payment_charge_request,
                            connector_auth_metadata,
                            grpc_headers,
                        ))
                        .await
                        .attach_printable("Failed to charge recurring payment")?;

                        let recurring_payment_charge_response = response.into_inner();

                        let ucs_data =
                            unified_connector_service::handle_unified_connector_service_response_for_recurring_payment_charge(
                                recurring_payment_charge_response.clone(),
                                router_data.status,
                            )
                            .attach_printable("Failed to deserialize UCS response")?;

                        let router_data_response = match ucs_data.router_data_response {
                            Ok((response, status)) => {
                                router_data.status = status;
                                Ok(response)
                            }
                            Err(err) => {
                                if let Some(attempt_status) = err.attempt_status {
                                    router_data.status = attempt_status;
                                }
                                Err(err)
                            }
                        };
                        router_data.response = router_data_response;
                        router_data.amount_captured =
                            recurring_payment_charge_response.captured_amount;
                        router_data.minor_amount_captured = recurring_payment_charge_response
                            .captured_amount
                            .map(common_utils::types::MinorUnit::new);
                        router_data.minor_amount_capturable = recurring_payment_charge_response
                            .capturable_money
                            .as_ref()
                            .map(|capturable_money| {
                                common_utils::types::MinorUnit::new(capturable_money.minor_amount)
                            });
                        if return_raw_connector_response.unwrap_or(false) {
                            router_data.raw_connector_response = recurring_payment_charge_response
                                .raw_connector_response
                                .clone()
                                .map(|raw_connector_response| {
                                    raw_connector_response.expose().into()
                                });
                        }
                        router_data.connector_http_status_code = Some(ucs_data.status_code);

                        ucs_data.connector_customer_id.map(|connector_customer_id| {
                            router_data.connector_customer = Some(connector_customer_id);
                        });
                        ucs_data.connector_response.map(|connector_response| {
                            router_data.connector_response = Some(connector_response);
                        });

                        Ok((router_data, (), recurring_payment_charge_response))
                    },
                ))
                .await?
            }
            ExternalVaultProxyUcsRequest::Authorize(payment_authorize_request) => {
                Box::pin(ucs_logging_wrapper(
            self.clone(),
            state,
            *payment_authorize_request,
            headers_builder,
            rollout_settings,
            |mut router_data, payment_authorize_request, grpc_headers| async move {
                // UCS connector errors are handled by the wrapper — see `ucs_logging_wrapper`.
                let response = Box::pin(client
                    .payment_authorize(
                        payment_authorize_request,
                        connector_auth_metadata,
                        grpc_headers,
                    ))
                    .await
                    .attach_printable("Failed to authorize payment")?;

                let payment_authorize_response = response.into_inner();

                let ucs_data =
                    unified_connector_service::handle_unified_connector_service_response_for_payment_authorize(
                        payment_authorize_response.clone(),
                        router_data.status,
                    )
                    .attach_printable("Failed to deserialize UCS response")?;

                let router_data_response = match ucs_data.router_data_response {
                    Ok((response, status)) => {
                        router_data.status = status;
                        Ok(response)
                    }
                    Err(err) => {
                        if let Some(attempt_status) = err.attempt_status {
                            router_data.status = attempt_status;
                        }
                        Err(err)
                    }
                };
                router_data.response = router_data_response;
                router_data.amount_captured = payment_authorize_response.captured_amount;
                router_data.minor_amount_captured = payment_authorize_response
                    .captured_amount
                    .map(common_utils::types::MinorUnit::new);
                router_data.minor_amount_capturable = payment_authorize_response
                    .capturable_amount
                    .map(common_utils::types::MinorUnit::new);
                if return_raw_connector_response.unwrap_or(false) {
                    router_data.raw_connector_response = payment_authorize_response
                        .raw_connector_response
                        .clone()
                        .map(|raw_connector_response| raw_connector_response.expose().into());
                }
                router_data.connector_http_status_code = Some(ucs_data.status_code);
                ucs_data.connector_response.map(|connector_response| {
                    router_data.connector_response = Some(connector_response);
                });

                Ok((router_data, (), payment_authorize_response))
            }
        )).await?
            }
        };

        *self = updated_router_data;
        Ok(())
    }
}

/// The UCS request shape for an external vault proxy payment.
#[cfg(feature = "v1")]
enum ExternalVaultProxyUcsRequest {
    RecurringPaymentCharge(Box<payments_grpc::RecurringPaymentServiceChargeRequest>),
    Authorize(Box<payments_grpc::PaymentServiceAuthorizeRequest>),
}

#[cfg(feature = "v1")]
trait GetUcsRequest {
    fn get_ucs_request(&self) -> RouterResult<ExternalVaultProxyUcsRequest>;
}

#[cfg(feature = "v1")]
impl GetUcsRequest for types::ExternalVaultProxyPaymentsRouterData {
    /// A vault alias accompanied by a network transaction ID is an MIT, and `payment_authorize`
    /// carries no mandate reference, so it has to go to the recurring charge endpoint instead.
    fn get_ucs_request(&self) -> RouterResult<ExternalVaultProxyUcsRequest> {
        match self.request.mandate_id.is_some() {
            true => payments_grpc::RecurringPaymentServiceChargeRequest::foreign_try_from(self)
                .change_context(ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to construct Recurring Payment Charge Request")
                .map(|request| {
                    ExternalVaultProxyUcsRequest::RecurringPaymentCharge(Box::new(request))
                }),
            false => payments_grpc::PaymentServiceAuthorizeRequest::foreign_try_from(self)
                .change_context(ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to construct Payment Authorize Request")
                .map(|request| ExternalVaultProxyUcsRequest::Authorize(Box::new(request))),
        }
    }
}
