use hyperswitch_domain_models::mandates;

#[cfg(feature = "v1")]
use crate::routes::webhooks::webhook_routes::MerchantConnectorWebhookUrl;
pub mod access_token;
pub mod callback_urls;
pub mod conditional_configs;
pub mod customers;
#[cfg(feature = "olap")]
pub mod filters;
pub mod flows;
pub mod gateway;
pub mod helpers;
#[cfg(feature = "olap")]
pub mod list;
pub mod multi_currency_processing;
pub mod operations;
pub mod session_token;

pub mod client_session;
#[cfg(feature = "retry")]
pub mod retry;
pub mod routing;
#[cfg(feature = "v1")]
pub mod server_integration;
#[cfg(feature = "v2")]
pub mod session_operation;
pub mod tokenization;
pub mod transformers;
pub mod types;
pub mod vault_session;
#[cfg(feature = "olap")]
use std::collections::HashMap;
use std::{
    collections::HashSet, fmt::Debug, marker::PhantomData, str::FromStr, sync::Arc, time::Instant,
    vec::IntoIter,
};

use external_services::grpc_client;
#[cfg(feature = "v2")]
pub mod payment_methods;

#[cfg(feature = "v2")]
use std::future;

#[cfg(feature = "v2")]
use api_models::payments::RevenueRecoveryGetIntentResponse;
use api_models::{self, enums, mandates::RecurringDetails, payments as payments_api};
pub use common_enums::enums::{CallConnectorAction, ExecutionMode, ExecutionPath, GatewaySystem};
use common_types::payments as common_payments_types;
#[cfg(feature = "v1")]
use common_utils::errors::ReportSwitchExt;
use common_utils::{
    ext_traits::{AsyncExt, StringExt},
    id_type, pii,
    types::{AmountConvertor, MinorUnit, Surcharge},
};
use diesel_models::{fraud_check::FraudCheck, refund as diesel_refund};
use error_stack::{report, ResultExt};
use euclid::backend::inputs as dsl_inputs;
use events::EventInfo;
use futures::future::join_all;
use helpers::{decrypt_paze_token, ApplePayData};
#[cfg(feature = "v1")]
use hyperswitch_domain_models::payments::{
    payment_attempt::MerchantConnectorAccountInformation, SurchargeMode,
};
#[cfg(feature = "v2")]
use hyperswitch_domain_models::payments::{
    PaymentAttemptListData, PaymentCancelData, PaymentCaptureData, PaymentConfirmData,
    PaymentIntentData, PaymentStatusData,
};
pub use hyperswitch_domain_models::{
    mandates::MandateData,
    payment_address::PaymentAddress,
    payments::{self as domain_payments, HeaderPayload},
    router_data::{PaymentMethodToken, RouterData},
    router_request_types::CustomerDetails,
};
use hyperswitch_domain_models::{
    payments::{self, payment_intent::CustomerData, ClickToPayMetaData},
    router_data::{AccessToken, FeatureData},
};
use hyperswitch_interfaces::api::{ConnectorSpecifications, ConnectorValidation};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
#[cfg(feature = "v2")]
use operations::ValidateStatusForOperation;
#[cfg(feature = "v1")]
use payment_methods::single_use_token;
use redis_interface::errors::RedisError;
use router_env::{instrument, tracing};
#[cfg(feature = "olap")]
use router_types::transformers::ForeignFrom;
use routing::{RoutingStage, StraightThroughRoutingInput, StraightThroughRoutingStage};
use rustc_hash::FxHashMap;
use scheduler::utils as pt_utils;
#[cfg(feature = "v2")]
pub use session_operation::payments_session_core;

#[cfg(feature = "v1")]
pub use self::operations::{
    PaymentApprove, PaymentCancel, PaymentCancelPostCapture, PaymentCancelPostCaptureSync,
    PaymentCapture, PaymentConfirm, PaymentCreate, PaymentExtendAuthorization,
    PaymentExternalVaultProxyConfirm, PaymentIncrementalAuthorization, PaymentPostSessionTokens,
    PaymentReject, PaymentSession, PaymentSessionUpdate, PaymentStatus, PaymentUpdate,
    PaymentUpdateMetadata,
};
use self::{
    conditional_configs::perform_decision_management,
    flows::{ConstructFlowSpecificData, Feature},
    gateway::context as gateway_context,
    operations::{BoxedOperation, Operation, PaymentResponse},
};
#[cfg(all(feature = "oltp", feature = "v1"))]
use super::unified_connector_service::call_unified_connector_service_for_surcharge_calculate;
use super::{
    errors::StorageErrorExt,
    payment_methods::surcharge_decision_configs,
    routing::{transaction_type_from_payments_dsl, TransactionData},
    unified_connector_service::{
        extract_gateway_system_from_payment_intent, should_call_unified_connector_service,
    },
};
#[cfg(feature = "v1")]
use crate::configs::settings::{ConnectorFilters, CrossCurrencyMitSupportedConnectors};
#[cfg(feature = "v1")]
use crate::core::blocklist::utils as blocklist_utils;
#[cfg(feature = "v1")]
use crate::core::card_testing_guard::utils as card_testing_guard_utils;
#[cfg(feature = "v1")]
use crate::core::debit_routing;
#[cfg(feature = "frm")]
use crate::core::fraud_check as frm_core;
#[cfg(any(feature = "v2", feature = "v1"))]
use crate::core::payment_methods::vault;
#[cfg(feature = "v2")]
use crate::core::revenue_recovery::map_to_recovery_payment_item;
#[cfg(feature = "v1")]
use crate::core::routing::helpers as routing_helpers;
#[cfg(all(feature = "v1", feature = "dynamic_routing"))]
use crate::types::api::convert_connector_data_to_routable_connectors;
use crate::{
    configs::settings::{
        ApplePayPreDecryptFlow, GooglePayPreDecryptFlow, PaymentFlow, PaymentMethodTokenFilter,
        PaymentMethodTypeTokenFilter,
    },
    consts,
    core::{
        configs::dimension_state::{
            Dimensions, DimensionsWithProcessorAndProviderMerchantId,
            DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
        },
        errors::{self, CustomResult, RouterResponse, RouterResult},
        payment_methods::{
            cards, network_tokenization, retrieve_payment_method_core,
            transformers as pm_transformers,
        },
        payments::helpers::{
            get_applepay_metadata, is_applepay_predecrypted_flow_supported,
            is_googlepay_predecrypted_flow_supported,
        },
        payouts, routing as core_routing,
        unified_authentication_service::types::{ClickToPay, UnifiedAuthenticationService},
        utils as core_utils,
    },
    db::StorageInterface,
    logger,
    routes::{
        app::ReqState,
        metrics,
        payment_methods::ParentPaymentMethodToken,
        payments::callback_routes::{ConnectorCallbackPath, PaymentCallbackRoute},
        SessionState,
    },
    services::{self, api::Authenticate, ConnectorRedirectResponse},
    types::{
        self as router_types,
        api::{self, ConnectorCallType, ConnectorCommon},
        domain,
        storage::{self, enums as storage_enums, payment_attempt::PaymentAttemptExt},
        transformers::ForeignTryInto,
    },
    utils::{
        self, add_apple_pay_flow_metrics, add_connector_http_status_code_metrics, Encode,
        OptionExt, ValueExt,
    },
    workflows::payment_sync,
};
#[cfg(feature = "v2")]
use crate::{core::revenue_recovery::get_workflow_entries, db::storage::payment_method};
#[cfg(feature = "v1")]
use crate::{
    core::{
        authentication as authentication_core, offer_engine,
        unified_connector_service::update_gateway_system_in_feature_metadata,
    },
    types::{api::authentication, BrowserInformation},
};

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: &domain::Profile,
    operation: Op,
    req: Req,
    get_tracker_response: operations::GetTrackerResponse<D>,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
) -> RouterResult<(
    D,
    Req,
    Option<domain::Customer>,
    Option<u16>,
    Option<u128>,
    common_types::domain::ConnectorResponseData,
)>
where
    F: Send + Clone + Sync,
    Req: Send + Sync + Authenticate,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone,
{
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    // Get the trackers related to track the state of the payment
    let operations::GetTrackerResponse { mut payment_data } = get_tracker_response;

    operation
        .to_domain()?
        .create_or_fetch_payment_method(state, &platform, profile, &mut payment_data)
        .await?;

    let (_operation, customer) = operation
        .to_domain()?
        .get_customer_details(
            state,
            &mut payment_data,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;

    operation
        .to_domain()?
        .run_decision_manager(state, &mut payment_data, profile)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to run decision manager")?;

    let connector = operation
        .to_domain()?
        .perform_routing(&platform, profile, state, &mut payment_data)
        .await?;

    let mut connector_http_status_code = None;
    let (payment_data, connector_response_data) = match connector {
        ConnectorCallType::PreDetermined(connector_data) => {
            let (mca_type_details, updated_customer, router_data, tokenization_action) =
                call_connector_service_prerequisites(
                    state,
                    req_state.clone(),
                    &platform,
                    connector_data.connector_data.clone(),
                    &operation,
                    &mut payment_data,
                    &customer,
                    call_connector_action.clone(),
                    None,
                    header_payload.clone(),
                    None,
                    profile,
                    false,
                    false, //should_retry_with_pan is set to false in case of PreDetermined ConnectorCallType
                    req.should_return_raw_response(),
                )
                .await?;

            let (call_connector_service_response, updated_state) =
                Box::pin(decide_unified_connector_service_call(
                    state,
                    req_state.clone(),
                    platform.get_processor(),
                    connector_data.connector_data.clone(),
                    &operation,
                    &mut payment_data,
                    call_connector_action.clone(),
                    None, // schedule_time is not used in PreDetermined ConnectorCallType
                    header_payload.clone(),
                    #[cfg(feature = "frm")]
                    None,
                    profile,
                    false,
                    false, //should_retry_with_pan is set to false in case of PreDetermined ConnectorCallType
                    req.should_return_raw_response(),
                    mca_type_details.clone(),
                    router_data,
                    tokenization_action,
                ))
                .await?;

            // Update customer at provider level before update_trackers
            let _updated_customer = operation
                .to_domain()?
                .update_customer(
                    &updated_state,
                    platform.get_provider(),
                    customer.clone(),
                    updated_customer,
                )
                .await?;

            let (router_data, _mca_type_details) = Box::pin(complete_connector_service(
                &updated_state,
                platform.get_processor(),
                &operation,
                &mut payment_data,
                profile,
                req.should_return_raw_response(),
                &connector_data.connector_data,
                call_connector_action.clone(),
                mca_type_details,
                req_state.clone(),
                header_payload.clone(),
                #[cfg(feature = "frm")]
                None,
                call_connector_service_response,
                &dimensions,
            ))
            .await?;

            let connector_response_data = common_types::domain::ConnectorResponseData {
                raw_connector_response: router_data.raw_connector_response.clone(),
            };

            let payments_response_operation = Box::new(PaymentResponse);

            connector_http_status_code = router_data.connector_http_status_code;
            add_connector_http_status_code_metrics(connector_http_status_code);

            payments_response_operation
                .to_post_update_tracker()?
                .save_pm_and_mandate(
                    state,
                    &router_data,
                    &platform,
                    &mut payment_data,
                    profile,
                    &dimensions,
                )
                .await?;

            let payment_data = payments_response_operation
                .to_post_update_tracker()?
                .update_tracker(
                    state,
                    platform.get_processor(),
                    platform.get_initiator(),
                    payment_data,
                    router_data,
                )
                .await?;

            (payment_data, connector_response_data)
        }
        ConnectorCallType::Retryable(connectors) => {
            let mut connectors = connectors.clone().into_iter();
            let connector_data = get_connector_data(&mut connectors)?;

            let (mca_type_details, updated_customer, router_data, tokenization_action) =
                call_connector_service_prerequisites(
                    state,
                    req_state.clone(),
                    &platform,
                    connector_data.connector_data.clone(),
                    &operation,
                    &mut payment_data,
                    &customer,
                    call_connector_action.clone(),
                    None,
                    header_payload.clone(),
                    None,
                    profile,
                    false,
                    false, //should_retry_with_pan is set to false in case of Retryable ConnectorCallType
                    req.should_return_raw_response(),
                )
                .await?;

            let (call_connector_service_response, updated_state) =
                Box::pin(decide_unified_connector_service_call(
                    state,
                    req_state.clone(),
                    platform.get_processor(),
                    connector_data.connector_data.clone(),
                    &operation,
                    &mut payment_data,
                    call_connector_action.clone(),
                    None, // schedule_time is not used in Retryable ConnectorCallType
                    header_payload.clone(),
                    #[cfg(feature = "frm")]
                    None,
                    profile,
                    true,
                    false, //should_retry_with_pan is set to false in case of PreDetermined ConnectorCallType
                    req.should_return_raw_response(),
                    mca_type_details.clone(),
                    router_data,
                    tokenization_action,
                ))
                .await?;

            // Update customer at provider level before update_trackers
            let _updated_customer = operation
                .to_domain()?
                .update_customer(
                    &updated_state,
                    platform.get_provider(),
                    customer.clone(),
                    updated_customer,
                )
                .await?;

            let (router_data, _mca_type_details) = Box::pin(complete_connector_service(
                &updated_state,
                platform.get_processor(),
                &operation,
                &mut payment_data,
                profile,
                req.should_return_raw_response(),
                &connector_data.connector_data,
                call_connector_action.clone(),
                mca_type_details,
                req_state.clone(),
                header_payload.clone(),
                #[cfg(feature = "frm")]
                None,
                call_connector_service_response,
                &dimensions,
            ))
            .await?;

            let connector_response_data = common_types::domain::ConnectorResponseData {
                raw_connector_response: router_data.raw_connector_response.clone(),
            };

            let payments_response_operation = Box::new(PaymentResponse);

            connector_http_status_code = router_data.connector_http_status_code;
            add_connector_http_status_code_metrics(connector_http_status_code);

            payments_response_operation
                .to_post_update_tracker()?
                .save_pm_and_mandate(
                    state,
                    &router_data,
                    &platform,
                    &mut payment_data,
                    profile,
                    &dimensions,
                )
                .await?;

            let payment_data = payments_response_operation
                .to_post_update_tracker()?
                .update_tracker(
                    state,
                    platform.get_processor(),
                    platform.get_initiator(),
                    payment_data,
                    router_data,
                )
                .await?;

            (payment_data, connector_response_data)
        }
        ConnectorCallType::SessionMultiple(vec) => todo!(),
        ConnectorCallType::Skip => (
            payment_data,
            common_types::domain::ConnectorResponseData {
                raw_connector_response: None,
            },
        ),
    };

    let payment_intent_status = payment_data.get_payment_intent().status;

    // Delete the tokens after payment
    payment_data
        .get_payment_attempt()
        .payment_token
        .as_ref()
        .zip(Some(payment_data.get_payment_attempt().payment_method_type))
        .map(|(token, _)| ParentPaymentMethodToken::return_key_for_token(token))
        .async_map(|key_for_token| async move {
            let _ = vault::delete_payment_token(state, &key_for_token, payment_intent_status)
                .await
                .inspect_err(|err| logger::error!("Failed to delete payment_token: {:?}", err));
        })
        .await;

    Ok((
        payment_data,
        req,
        customer,
        connector_http_status_code,
        None,
        connector_response_data,
    ))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn internal_payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: &domain::Profile,
    operation: Op,
    req: Req,
    get_tracker_response: operations::GetTrackerResponse<D>,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
) -> RouterResult<(
    D,
    Req,
    Option<u16>,
    Option<u128>,
    common_types::domain::ConnectorResponseData,
)>
where
    F: Send + Clone + Sync,
    Req: Send + Sync + Authenticate,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone + serde::Serialize,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    // Get the trackers related to track the state of the payment
    let operations::GetTrackerResponse { mut payment_data } = get_tracker_response;

    let connector_data = operation
        .to_domain()?
        .get_connector_from_request(state, &req, &mut payment_data)
        .await?;

    let merchant_connector_account = payment_data
        .get_merchant_connector_details()
        .map(domain::MerchantConnectorAccountTypeDetails::MerchantConnectorDetails)
        .ok_or_else(|| {
            error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Merchant connector details not found in payment data")
        })?;

    operation
        .to_domain()?
        .populate_payment_data(
            state,
            &mut payment_data,
            platform.get_processor(),
            profile,
            &connector_data,
        )
        .await?;

    let guest_customer = payment_data
        .get_payment_intent()
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.peek().as_object())
        .and_then(|metadata_map| metadata_map.get("guest_customer"))
        .and_then(|guest_value| {
            guest_value
                .clone()
                .parse_value::<hyperswitch_domain_models::payments::GuestCustomer>("guest_customer")
                .ok()
        });

    let router_data = connector_service_decider(
        state,
        req_state.clone(),
        &platform,
        connector_data.clone(),
        &operation,
        &mut payment_data,
        call_connector_action.clone(),
        header_payload.clone(),
        profile,
        req.should_return_raw_response(),
        merchant_connector_account,
        guest_customer,
    )
    .await?;

    let connector_response_data = common_types::domain::ConnectorResponseData {
        raw_connector_response: router_data.raw_connector_response.clone(),
    };

    let payments_response_operation = Box::new(PaymentResponse);

    let connector_http_status_code = router_data.connector_http_status_code;
    add_connector_http_status_code_metrics(connector_http_status_code);

    let payment_data = payments_response_operation
        .to_post_update_tracker()?
        .update_tracker(
            state,
            platform.get_processor(),
            platform.get_initiator(),
            payment_data,
            router_data,
        )
        .await?;

    Ok((
        payment_data,
        req,
        connector_http_status_code,
        None,
        connector_response_data,
    ))
}

/// Whether a rejection reached us before the connector was called, so the payment can be put back
/// to the state it had before the pre-update tracker committed. A response-phase failure must not
/// be rolled back, since the outcome is then unknown.
#[cfg(feature = "v1")]
trait PreCallRejection {
    fn rejected_before_connector_call(&self) -> bool;
}

#[cfg(feature = "v1")]
impl PreCallRejection for error_stack::Report<errors::ApiErrorResponse> {
    fn rejected_before_connector_call(&self) -> bool {
        self.downcast_ref::<errors::ConnectorError>()
            .is_some_and(|connector_error| {
                matches!(
                    connector_error,
                    errors::ConnectorError::NotSupported { .. }
                        | errors::ConnectorError::NotImplemented(_)
                        | errors::ConnectorError::MissingRequiredField { .. }
                        | errors::ConnectorError::MissingRequiredFields { .. }
                        | errors::ConnectorError::RequestEncodingFailed
                        | errors::ConnectorError::FailedToObtainAuthType
                        | errors::ConnectorError::InvalidConnectorName
                )
            })
    }
}

/// The attempt and intent as they were fetched from the DB, before this flow mutated them.
#[cfg(feature = "v1")]
pub trait PreviousDbRecords {
    fn get_previous_db_records(&self) -> &(storage::PaymentAttempt, storage::PaymentIntent);
}

#[cfg(feature = "v1")]
impl<F: Clone> PreviousDbRecords for PaymentData<F> {
    fn get_previous_db_records(&self) -> &(storage::PaymentAttempt, storage::PaymentIntent) {
        &self.previous_db_records
    }
}

/// Put the payment back to the state it had when it was fetched from the DB, so a UCS rejection
/// leaves it retryable as the direct path does. A write failure is logged and swallowed.
#[cfg(feature = "v1")]
async fn restore_pre_call_state<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    payment_data: &D,
) where
    F: Send + Clone + Sync + Debug + 'static,
    D: OperationSessionGetters<F> + PreviousDbRecords + Send + Sync,
{
    let (attempt, intent) = payment_data.get_previous_db_records();

    let storage_scheme = processor.get_storage_scheme();
    let key_store = processor.get_key_store();

    let attempt_update = storage::PaymentAttemptUpdate::ConfirmUpdate {
        net_amount: attempt.net_amount.clone(),
        currency: payment_data.get_currency(),
        status: attempt.status,
        authentication_type: attempt.authentication_type,
        capture_method: attempt.capture_method,
        payment_method: attempt.payment_method,
        browser_info: attempt.browser_info.clone(),
        connector: attempt.connector.clone(),
        account_information: Some(attempt.account_information.clone().unwrap_or_default()),
        payment_token: attempt.payment_token.clone(),
        payment_method_data: attempt.payment_method_data.clone(),
        payment_method_type: attempt.payment_method_type,
        payment_experience: attempt.payment_experience,
        business_sub_label: attempt.business_sub_label.clone(),
        straight_through_algorithm: attempt.straight_through_algorithm.clone(),
        error_code: Some(attempt.error_code.clone()),
        error_message: Some(attempt.error_message.clone()),
        updated_by: storage_scheme.inner().to_string(),
        merchant_connector_id: attempt.merchant_connector_id.clone(),
        external_three_ds_authentication_attempted: attempt
            .external_three_ds_authentication_attempted,
        external_threeds_authentication_type: attempt.external_threeds_authentication_type,
        authentication_connector: attempt.authentication_connector.clone(),
        authentication_id: attempt.authentication_id.clone(),
        payment_method_billing_address_id: attempt.payment_method_billing_address_id.clone(),
        fingerprint_id: attempt.fingerprint_id.clone(),
        fingerprint_type: attempt.fingerprint_type,
        payment_method_id: attempt.payment_method_id.clone(),
        client_source: attempt.client_source.clone(),
        client_version: attempt.client_version.clone(),
        customer_acceptance: attempt.customer_acceptance.clone(),
        installment_data: attempt.installment_data.clone(),
        connector_mandate_detail: attempt.connector_mandate_detail.clone(),
        tokenization: attempt.tokenization,
        card_discovery: attempt.card_discovery,
        routing_approach: attempt.routing_approach.clone(),
        connector_request_reference_id: attempt.connector_request_reference_id.clone(),
        network_transaction_id: attempt.network_transaction_id.clone(),
        network_transaction_link_id: attempt.network_transaction_link_id.clone(),
        is_stored_credential: attempt.is_stored_credential,
        request_extended_authorization: attempt.request_extended_authorization,
        external_surcharge_details: attempt.external_surcharge_details.clone(),
        applied_offer_details: attempt.applied_offer_details.clone(),
        applied_overrides: attempt.applied_overrides.clone(),
        active_frm_id: attempt.active_frm_id.clone(),
        setup_future_usage_applied: attempt.setup_future_usage_applied,
    };

    let intent_update = storage::PaymentIntentUpdate::PGStatusUpdate {
        status: enums::IntentStatus::from(attempt.status),
        updated_by: storage_scheme.inner().to_string(),
        incremental_authorization_allowed: intent.incremental_authorization_allowed,
        feature_metadata: intent.feature_metadata.clone(),
    };

    let (attempt_result, intent_result) = tokio::join!(
        state.store.update_payment_attempt_with_attempt_id(
            attempt.clone(),
            attempt_update,
            storage_scheme,
            key_store,
        ),
        state
            .store
            .update_payment_intent(intent.clone(), intent_update, key_store, storage_scheme),
    );

    if let Err(restore_error) = attempt_result {
        logger::error!(?restore_error, "failed to restore the payment attempt");
    }

    if let Err(restore_error) = intent_result {
        logger::error!(?restore_error, "failed to restore the payment intent");
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    profile_id_from_auth_layer: Option<id_type::ProfileId>,
    operation: Op,
    req: Req,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    auth_flow: services::AuthFlow,
    eligible_connectors: Option<Vec<enums::RoutableConnectors>>,
    header_payload: HeaderPayload,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
    payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
) -> RouterResult<(D, Req, Option<u16>, Option<u128>)>
where
    F: Send + Clone + Sync + Debug + 'static,
    Req: Authenticate + Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F>
        + OperationSessionSetters<F>
        + PreviousDbRecords
        + Send
        + Sync
        + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone + router_types::Capturable + 'static + serde::Serialize,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    tracing::Span::current().record(
        "merchant_id",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
    );
    let (operation, validate_result) = operation
        .to_validate_request()?
        .validate_request(&req, platform.get_processor())?;

    let feature_config = core_utils::get_feature_config(state, platform, dimensions).await;
    let payment_method_fetch_data = operation
        .to_domain()?
        .fetch_payment_method(
            state,
            &req,
            platform,
            &feature_config,
            profile_id_from_auth_layer.as_ref(),
            payment_pre_fetched_info.as_ref(),
        )
        .await?;
    tracing::Span::current().record("payment_id", format!("{}", validate_result.payment_id));

    // get profile from headers
    let operations::GetTrackerResponse {
        operation,
        customer_details,
        mut payment_data,
        business_profile,
        mandate_type,
    } = operation
        .to_get_tracker()?
        .get_trackers(
            state,
            &validate_result.payment_id,
            &req,
            platform,
            auth_flow,
            operations::PaymentFlowKind::Standard,
            &header_payload,
            payment_method_fetch_data,
            dimensions,
            payment_pre_fetched_info,
            profile_id_from_auth_layer.as_ref(),
        )
        .await?;

    // The attempt and intent as fetched from the DB, before this flow mutates them.
    let previous_attempt = payment_data.get_payment_attempt().clone();
    let previous_intent = payment_data.get_payment_intent().clone();
    payment_data.set_previous_db_records(previous_attempt, previous_intent);

    let dimensions = dimensions.with_profile_id(business_profile.get_id().clone());
    let dimensions_with_org = dimensions
        .with_organization_id(platform.get_processor().get_account().get_org_id().clone())
        .without_provider_merchant_id()
        .clone();

    operation
        .to_get_tracker()?
        .validate_request_with_state(
            state,
            &req,
            &mut payment_data,
            &business_profile,
            &dimensions_with_org,
        )
        .await?;

    core_utils::validate_profile_id_from_auth_layer(
        profile_id_from_auth_layer,
        &payment_data.get_payment_intent().clone(),
    )?;

    let (operation, mut customer) = operation
        .to_domain()?
        // get_customer_details
        .get_or_create_customer_details(
            state,
            &mut payment_data,
            customer_details, // TODO: Remove this field after implicit customer update is removed
            platform.get_provider(),
            platform.get_initiator(),
            &dimensions,
            mandate_type,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;

    let connector_customer_map = customer
        .as_ref()
        .and_then(|customer| customer.connector_customer.as_ref());

    let merchant_connector_id = payment_data
        .get_payment_attempt()
        .merchant_connector_id
        .clone();

    let connector_customer_id = connector_customer_map.and_then(|cc| {
        merchant_connector_id.and_then(|mca_id| {
            cc.clone()
                .expose()
                .get(mca_id.get_string_repr())
                .and_then(|val| val.as_str().map(String::from))
        })
    });

    payment_data.set_connector_customer_id(connector_customer_id);

    let authentication_type = Box::pin(call_decision_manager(
        state,
        platform.get_processor(),
        &business_profile,
        &payment_data,
    ))
    .await?;

    payment_data.set_authentication_type_in_attempt(authentication_type);

    operation
        .to_domain()?
        .apply_three_ds_authentication_strategy(state, &mut payment_data, &business_profile)
        .await;

    // Must run before choose_connector so the routing DSL sees `surcharge_amount`
    // (CIT: from Redis; MIT: computed inline via UCS).
    populate_external_surcharge_details(
        state,
        platform.get_processor(),
        &business_profile,
        &mut payment_data,
    )
    .await?;

    let (mut connector, wallet_session_override) = choose_connector(
        &operation,
        state,
        &req,
        platform.get_processor(),
        &business_profile,
        &feature_config,
        &mut payment_data,
        eligible_connectors.as_ref(),
        mandate_type,
        &dimensions,
        call_connector_action.clone(),
        customer
            .as_ref()
            .and_then(|customer| customer.preferred_connectors.clone()),
    )
    .await?;

    let (payment_method_token, wallet_merchant_connector_account) =
        get_decrypted_wallet_pm_token_and_set_pm_data(
            &operation,
            state,
            platform,
            &business_profile,
            &mut payment_data,
            connector.as_ref(),
        )
        .await?;

    override_wallet_session_connector(
        state,
        platform.get_processor(),
        &business_profile,
        &mut payment_data,
        &mut connector,
        payment_method_token.as_ref(),
        wallet_session_override.then_some(WalletConfirmRouting {
            dimensions: &dimensions,
            eligible_connectors: eligible_connectors.as_ref(),
            customer: customer.as_ref(),
            merchant_connector_account: wallet_merchant_connector_account.as_ref(),
        }),
    )
    .await;

    payment_method_token.map(|token| payment_data.set_payment_method_token(Some(token)));

    operation
        .to_domain()?
        .create_payment_method(
            state,
            &req,
            platform,
            &mut payment_data,
            customer.as_ref(),
            &business_profile,
            &feature_config,
        )
        .await?;

    let (connector, debit_routing_output) = debit_routing::perform_debit_routing(
        &operation,
        state,
        &business_profile,
        &mut payment_data,
        connector,
    )
    .await;

    let should_add_task_to_process_tracker = should_add_task_to_process_tracker(&payment_data);

    let locale = header_payload.locale.clone();

    payment_data = tokenize_in_router_when_confirm_false_or_external_authentication(
        state,
        &operation,
        &mut payment_data,
        &validate_result,
        platform,
        &business_profile,
        &feature_config,
    )
    .await?;

    let mut connector_http_status_code = None;
    let mut external_latency = None;
    let mut current_flow_info_for_recurrence_webhook = None;
    if let Some(connector_details) = connector {
        // Fetch and check FRM configs
        #[cfg(feature = "frm")]
        let mut frm_info = None;
        #[allow(unused_variables, unused_mut)]
        let mut should_continue_transaction: bool = true;
        #[cfg(feature = "frm")]
        let mut should_continue_capture: bool = true;
        #[cfg(feature = "frm")]
        let frm_configs = if state.conf.frm.enabled {
            Box::pin(frm_core::call_frm_before_connector_call(
                &operation,
                platform,
                &mut payment_data,
                &business_profile,
                state,
                &mut frm_info,
                &mut should_continue_transaction,
                &mut should_continue_capture,
                &dimensions,
            ))
            .await?
        } else {
            None
        };

        #[cfg(feature = "frm")]
        logger::debug!(
            "frm_configs: {:?}\nshould_continue_transaction: {:?}\nshould_continue_capture: {:?}",
            frm_configs,
            should_continue_transaction,
            should_continue_capture,
        );

        let is_eligible_for_uas =
            helpers::is_merchant_eligible_authentication_service(platform.get_processor(), state)
                .await?;

        if <Req as Authenticate>::is_external_three_ds_data_passed_by_merchant(&req) {
            let maybe_connector_enum = match &connector_details {
                ConnectorCallType::PreDetermined(connector_data) => {
                    Some(connector_data.connector_data.connector_name)
                }
                ConnectorCallType::Retryable(connector_list) => connector_list
                    .first()
                    .map(|c| c.connector_data.connector_name),
                ConnectorCallType::SessionMultiple(_) => None,
            };

            if let Some(connector_enum) = maybe_connector_enum {
                if connector_enum.is_separate_authentication_supported() {
                    logger::info!(
                        "Proceeding with external authentication data provided by the merchant for connector: {:?}",
                        connector_enum
                    );
                }
            }
        } else if is_eligible_for_uas {
            operation
                .to_domain()?
                .call_unified_authentication_service_if_eligible(
                    state,
                    &mut payment_data,
                    &mut should_continue_transaction,
                    &connector_details,
                    &business_profile,
                    platform,
                    mandate_type,
                )
                .await?;
        } else {
            logger::info!(
                "skipping authentication service call since the merchant is not eligible."
            );

            operation
                .to_domain()?
                .call_external_three_ds_authentication_if_eligible(
                    state,
                    &mut payment_data,
                    &mut should_continue_transaction,
                    &connector_details,
                    &business_profile,
                    platform.get_processor(),
                    platform.get_initiator(),
                    mandate_type,
                )
                .await?;
        };

        operation
            .to_domain()?
            .payments_dynamic_tax_calculation(
                state,
                &mut payment_data,
                &connector_details,
                &business_profile,
                platform.get_processor(),
            )
            .await?;

        // Post-FRM keeps the payment authorised-only until the FRM decision, so the capture
        // method must not fall back to automatic while this hold is in place.
        #[cfg(feature = "frm")]
        let post_frm_capture_hold = !should_continue_capture;
        #[cfg(not(feature = "frm"))]
        let post_frm_capture_hold = false;

        if should_continue_transaction {
            #[cfg(feature = "frm")]
            match (
                should_continue_capture,
                payment_data.get_payment_attempt().capture_method,
            ) {
                (
                    false,
                    Some(storage_enums::CaptureMethod::Automatic)
                    | Some(storage_enums::CaptureMethod::SequentialAutomatic),
                )
                | (false, Some(storage_enums::CaptureMethod::Scheduled)) => {
                    if let Some(info) = &mut frm_info {
                        if let Some(frm_data) = &mut info.frm_data {
                            frm_data.fraud_check.payment_capture_method =
                                payment_data.get_payment_attempt().capture_method;
                        }
                    }
                    payment_data
                        .set_capture_method_in_attempt(storage_enums::CaptureMethod::Manual);
                    logger::debug!("payment_id : {:?} capture method has been changed to manual, since it has configured Post FRM flow",payment_data.get_payment_attempt().payment_id);
                }
                _ => (),
            };

            payment_data = match connector_details {
                ConnectorCallType::PreDetermined(ref connector) => {
                    #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                    let routable_connectors = convert_connector_data_to_routable_connectors(
                        std::slice::from_ref(connector),
                    )
                    .map_err(|e| logger::error!(routable_connector_error=?e))
                    .unwrap_or_default();

                    let schedule_time = if should_add_task_to_process_tracker {
                        let connector_enum = connector
                            .connector_data
                            .connector
                            .id()
                            .parse::<common_enums::connector_enums::Connector>()
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Invalid connector name")?;
                        let dimensions = Dimensions::new()
                            .with_processor_merchant_id(
                                platform.get_processor().get_processor_merchant_id(),
                            )
                            .with_connector(connector_enum);
                        payment_sync::get_sync_process_schedule_time(
                            &*state.store,
                            state.superposition_service.as_ref(),
                            &dimensions,
                            0,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed while getting process schedule time")?
                    } else {
                        None
                    };

                    let (merchant_connector_account, router_data, tokenization_action) =
                        Box::pin(call_connector_service_prerequisites(
                            state,
                            platform,
                            connector.connector_data.clone(),
                            &operation,
                            &mut payment_data,
                            &validate_result,
                            &business_profile,
                            false,
                            None,
                            &feature_config,
                            post_frm_capture_hold,
                        ))
                        .await?;

                    let (updated_customer, call_connector_service_response, updated_state) =
                        Box::pin(decide_unified_connector_service_call(
                            state,
                            platform.get_processor(),
                            platform.get_initiator(),
                            connector.connector_data.clone(),
                            &operation,
                            &mut payment_data,
                            connector_customer_map,
                            call_connector_action.clone(),
                            shadow_ucs_call_connector_action.clone(),
                            &validate_result,
                            schedule_time,
                            header_payload.clone(),
                            &business_profile,
                            false,
                            merchant_connector_account.clone(),
                            router_data,
                            tokenization_action,
                        ))
                        .await?;

                    // Update customer at provider level before update_trackers
                    customer = operation
                        .to_domain()?
                        .update_customer(
                            &updated_state,
                            platform.get_provider(),
                            customer,
                            updated_customer,
                        )
                        .await?;

                    let (router_data, mca) = match Box::pin(complete_connector_service(
                        &updated_state,
                        platform.get_processor(),
                        &operation,
                        &mut payment_data,
                        &business_profile,
                        <Req as Authenticate>::should_return_raw_response(&req),
                        &connector.connector_data,
                        call_connector_action.clone(),
                        merchant_connector_account,
                        req_state.clone(),
                        header_payload.clone(),
                        #[cfg(feature = "frm")]
                        frm_info.as_ref().and_then(|fi| fi.suggested_action),
                        #[cfg(not(feature = "frm"))]
                        None,
                        call_connector_service_response,
                        &dimensions.without_profile_id(),
                    ))
                    .await
                    {
                        Ok(result) => result,
                        Err(api_error) => {
                            if api_error.rejected_before_connector_call() {
                                restore_pre_call_state(
                                    state,
                                    platform.get_processor(),
                                    &payment_data,
                                )
                                .await;
                            }
                            return Err(api_error);
                        }
                    };

                    let op_ref = &operation;
                    let should_trigger_post_processing_flows = is_operation_confirm(&operation);

                    let operation = Box::new(PaymentResponse);

                    connector_http_status_code = router_data.connector_http_status_code;
                    external_latency = router_data.external_latency;
                    current_flow_info_for_recurrence_webhook = router_data.current_flow_info();
                    //add connector http status code metrics
                    add_connector_http_status_code_metrics(connector_http_status_code);

                    handle_pm_and_mandate_post_update(
                        state,
                        operation.as_ref(),
                        &router_data,
                        platform,
                        &mut payment_data,
                        &business_profile,
                        req.get_payment_method_data(),
                        &feature_config,
                        &dimensions.without_profile_id(),
                    )
                    .await?;

                    let router_data_for_pm_mandate = router_data.clone();
                    let mut payment_data = operation
                        .to_post_update_tracker()?
                        .update_tracker(
                            state,
                            platform.get_processor(),
                            platform.get_provider(),
                            customer.as_ref(),
                            payment_data,
                            router_data,
                            &locale,
                            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                            routable_connectors,
                            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                            &business_profile,
                            &dimensions.without_profile_id(),
                        )
                        .await?;

                    operation
                        .to_post_update_tracker()?
                        .update_pm_and_mandate(
                            state,
                            platform.get_provider(),
                            platform.get_initiator(),
                            &payment_data,
                            &router_data_for_pm_mandate,
                            &feature_config,
                        )
                        .await?;

                    if should_trigger_post_processing_flows {
                        complete_postprocessing_steps_if_required(
                            state,
                            platform.get_processor(),
                            &business_profile,
                            &mca,
                            &connector.connector_data,
                            &mut payment_data,
                            op_ref,
                            Some(header_payload.clone()),
                        )
                        .await?;
                    }

                    if is_eligible_for_uas {
                        complete_confirmation_for_click_to_pay_if_required(
                            state,
                            platform.get_processor(),
                            &payment_data,
                        )
                        .await?;
                    }

                    payment_data
                }

                ConnectorCallType::Retryable(ref connectors) => {
                    #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                    let routable_connectors =
                        convert_connector_data_to_routable_connectors(connectors)
                            .map_err(|e| logger::error!(routable_connector_error=?e))
                            .unwrap_or_default();

                    let mut connectors = connectors.clone().into_iter();

                    let (connector_data, routing_decision) =
                        get_connector_data_with_routing_decision(
                            &mut connectors,
                            &business_profile,
                            debit_routing_output,
                        )?;

                    let schedule_time = if should_add_task_to_process_tracker {
                        let connector_enum = connector_data
                            .connector
                            .id()
                            .parse::<common_enums::connector_enums::Connector>()
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Invalid connector name")?;
                        let dimensions = Dimensions::new()
                            .with_processor_merchant_id(
                                platform.get_processor().get_processor_merchant_id(),
                            )
                            .with_connector(connector_enum);
                        payment_sync::get_sync_process_schedule_time(
                            &*state.store,
                            state.superposition_service.as_ref(),
                            &dimensions,
                            0,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed while getting process schedule time")?
                    } else {
                        None
                    };

                    let (merchant_connector_account, router_data, tokenization_action) =
                        Box::pin(call_connector_service_prerequisites(
                            state,
                            platform,
                            connector_data.clone(),
                            &operation,
                            &mut payment_data,
                            &validate_result,
                            &business_profile,
                            false,
                            routing_decision,
                            &feature_config,
                            post_frm_capture_hold,
                        ))
                        .await?;

                    let (updated_customer, call_connector_service_response, updated_state) =
                        Box::pin(decide_unified_connector_service_call(
                            state,
                            platform.get_processor(),
                            platform.get_initiator(),
                            connector_data.clone(),
                            &operation,
                            &mut payment_data,
                            connector_customer_map,
                            call_connector_action.clone(),
                            shadow_ucs_call_connector_action,
                            &validate_result,
                            schedule_time,
                            header_payload.clone(),
                            &business_profile,
                            false,
                            merchant_connector_account.clone(),
                            router_data,
                            tokenization_action,
                        ))
                        .await?;

                    // Update customer at provider level before update_trackers
                    customer = operation
                        .to_domain()?
                        .update_customer(
                            &updated_state,
                            platform.get_provider(),
                            customer,
                            updated_customer,
                        )
                        .await?;

                    let (router_data, mca) = match Box::pin(complete_connector_service(
                        &updated_state,
                        platform.get_processor(),
                        &operation,
                        &mut payment_data,
                        &business_profile,
                        <Req as Authenticate>::should_return_raw_response(&req),
                        &connector_data,
                        call_connector_action.clone(),
                        merchant_connector_account,
                        req_state.clone(),
                        header_payload.clone(),
                        #[cfg(feature = "frm")]
                        frm_info.as_ref().and_then(|fi| fi.suggested_action),
                        #[cfg(not(feature = "frm"))]
                        None,
                        call_connector_service_response,
                        &dimensions.without_profile_id(),
                    ))
                    .await
                    {
                        Ok(result) => result,
                        Err(api_error) => {
                            if api_error.rejected_before_connector_call() {
                                restore_pre_call_state(
                                    state,
                                    platform.get_processor(),
                                    &payment_data,
                                )
                                .await;
                            }
                            return Err(api_error);
                        }
                    };

                    #[cfg(all(feature = "retry", feature = "v1"))]
                    let mut router_data = router_data;
                    #[cfg(all(feature = "retry", feature = "v1"))]
                    {
                        use crate::core::payments::retry::{self, GsmValidation};

                        let config_bool = retry::config_should_call_gsm(
                            state,
                            &dimensions,
                            &business_profile,
                            customer.as_ref().map(|c| c.get_id()),
                        )
                        .await;

                        if config_bool && router_data.should_call_gsm() {
                            (router_data, customer) = retry::do_gsm_actions(
                                state,
                                req_state.clone(),
                                &mut payment_data,
                                connectors,
                                &connector_data,
                                router_data,
                                platform,
                                &operation,
                                customer,
                                &validate_result,
                                schedule_time,
                                #[cfg(feature = "frm")]
                                frm_info.as_ref().and_then(|fi| fi.suggested_action),
                                #[cfg(not(feature = "frm"))]
                                None,
                                &business_profile,
                                &feature_config,
                                &dimensions,
                                post_frm_capture_hold,
                            )
                            .await?;
                        };
                    }

                    let op_ref = &operation;
                    let should_trigger_post_processing_flows = is_operation_confirm(&operation);

                    let operation = Box::new(PaymentResponse);
                    connector_http_status_code = router_data.connector_http_status_code;
                    external_latency = router_data.external_latency;
                    current_flow_info_for_recurrence_webhook = router_data.current_flow_info();
                    //add connector http status code metrics
                    add_connector_http_status_code_metrics(connector_http_status_code);

                    handle_pm_and_mandate_post_update(
                        state,
                        operation.as_ref(),
                        &router_data,
                        platform,
                        &mut payment_data,
                        &business_profile,
                        req.get_payment_method_data(),
                        &feature_config,
                        &dimensions.without_profile_id(),
                    )
                    .await?;

                    let router_data_for_pm_mandate = router_data.clone();
                    let mut payment_data = operation
                        .to_post_update_tracker()?
                        .update_tracker(
                            state,
                            platform.get_processor(),
                            platform.get_provider(),
                            customer.as_ref(),
                            payment_data,
                            router_data,
                            &locale,
                            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                            routable_connectors,
                            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                            &business_profile,
                            &dimensions.without_profile_id(),
                        )
                        .await?;

                    operation
                        .to_post_update_tracker()?
                        .update_pm_and_mandate(
                            state,
                            platform.get_provider(),
                            platform.get_initiator(),
                            &payment_data,
                            &router_data_for_pm_mandate,
                            &feature_config,
                        )
                        .await?;

                    if should_trigger_post_processing_flows {
                        complete_postprocessing_steps_if_required(
                            state,
                            platform.get_processor(),
                            &business_profile,
                            &mca,
                            &connector_data,
                            &mut payment_data,
                            op_ref,
                            Some(header_payload.clone()),
                        )
                        .await?;
                    }

                    if is_eligible_for_uas {
                        complete_confirmation_for_click_to_pay_if_required(
                            state,
                            platform.get_processor(),
                            &payment_data,
                        )
                        .await?;
                    }

                    payment_data
                }

                ConnectorCallType::SessionMultiple(connectors) => {
                    let session_surcharge_details =
                        Box::pin(call_surcharge_decision_management_for_session_flow(
                            state,
                            platform.get_processor(),
                            &business_profile,
                            payment_data.get_payment_attempt(),
                            payment_data.get_payment_intent(),
                            payment_data.get_billing_address(),
                            &connectors,
                        ))
                        .await?;

                    vault_session::populate_vault_session_details(
                        state,
                        req_state.clone(),
                        &customer,
                        platform,
                        &operation,
                        &business_profile,
                        &mut payment_data,
                        header_payload.clone(),
                        feature_config.is_payment_method_modular_allowed,
                    )
                    .await?;

                    Box::pin(call_multiple_connectors_service(
                        state,
                        platform.get_processor(),
                        connectors,
                        &operation,
                        payment_data,
                        session_surcharge_details,
                        &business_profile,
                        header_payload.clone(),
                        <Req as Authenticate>::should_return_raw_response(&req),
                    ))
                    .await?
                }
            };

            #[cfg(feature = "frm")]
            if let Some(fraud_info) = &mut frm_info {
                #[cfg(feature = "v1")]
                Box::pin(frm_core::post_payment_frm_core(
                    state,
                    req_state,
                    platform,
                    &mut payment_data,
                    fraud_info,
                    frm_configs
                        .clone()
                        .ok_or(errors::ApiErrorResponse::MissingRequiredField {
                            field_name: "frm_configs".into(),
                        })
                        .attach_printable("Frm configs label not found")?,
                    &mut should_continue_capture,
                ))
                .await?;
            }
        } else {
            (_, payment_data) = operation
                .to_update_tracker()?
                .update_trackers(
                    state,
                    req_state,
                    platform.get_processor(),
                    payment_data.clone(),
                    #[cfg(feature = "frm")]
                    frm_info.and_then(|info| info.suggested_action),
                    #[cfg(not(feature = "frm"))]
                    None,
                    header_payload.clone(),
                    &dimensions.without_profile_id(),
                )
                .await?;
        }

        let payment_intent_status = payment_data.get_payment_intent().status;
        let retain_payment_method_token_for_retry = payment_intent_status
            .is_eligible_for_manual_retry()
            && business_profile.is_manual_retry_enabled == Some(true)
            && business_profile.intent_fulfillment_time.is_some()
            && payment_data
                .get_payment_method_info()
                .is_some_and(|payment_method| {
                    payment_method.version == common_enums::ApiVersion::V2
                });

        payment_data
            .get_payment_attempt()
            .payment_token
            .as_ref()
            .zip(payment_data.get_payment_attempt().payment_method)
            .map(ParentPaymentMethodToken::create_key_for_token)
            .async_map(|key_for_hyperswitch_token| async move {
                if key_for_hyperswitch_token
                    .should_delete_payment_method_token(payment_intent_status)
                    && !retain_payment_method_token_for_retry
                {
                    let _ = key_for_hyperswitch_token.delete(state).await;
                }
            })
            .await;
    } else {
        (_, payment_data) = operation
            .to_update_tracker()?
            .update_trackers(
                state,
                req_state,
                platform.get_processor(),
                payment_data.clone(),
                None,
                header_payload.clone(),
                &dimensions.without_profile_id(),
            )
            .await?;
    }

    let cloned_payment_data = payment_data.clone();

    #[cfg(feature = "v1")]
    operation
        .to_domain()?
        .store_extended_card_info_temporarily(
            state,
            payment_data.get_payment_intent().get_id(),
            &business_profile,
            payment_data.get_payment_method_data(),
        )
        .await?;

    let should_delay_webhook_for_recurring_payment = current_flow_info_for_recurrence_webhook
        .is_some()
        && payment_data
            .get_payment_attempt_connector()
            .and_then(|connector_name| {
                api::ConnectorData::get_connector_by_name(
                    &state.conf.connectors,
                    connector_name,
                    api::GetToken::Connector,
                    None,
                )
                .ok()
            })
            .and_then(|connector_data| {
                let setup_future_usage = payment_data.get_payment_intent().setup_future_usage;
                connector_data
                    .connector
                    .is_payment_recurrence_operation_needed(
                        setup_future_usage,
                        current_flow_info_for_recurrence_webhook,
                    )
            })
            .unwrap_or(false);

    if !should_delay_webhook_for_recurring_payment {
        utils::trigger_payments_webhook(
            platform,
            business_profile,
            cloned_payment_data,
            state,
            operation,
        )
        .await
        .map_err(|error| logger::warn!(payments_outgoing_webhook_error=?error))
        .ok();
    }

    Ok((
        payment_data,
        req,
        connector_http_status_code,
        external_latency,
    ))
}

#[cfg(feature = "v1")]
// This function is intended for use when the feature being implemented is not aligned with the
// core payment operations.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn proxy_for_payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<id_type::ProfileId>,
    operation: Op,
    req: Req,
    call_connector_action: CallConnectorAction,
    auth_flow: services::AuthFlow,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<(D, Req, Option<u16>, Option<u128>)>
where
    F: Send + Clone + Sync,
    Req: Authenticate + Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector: services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>
        + Send
        + Sync,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    tracing::Span::current().record(
        "merchant_id",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
    );
    let (operation, validate_result) = operation
        .to_validate_request()?
        .validate_request(&req, platform.get_processor())?;

    tracing::Span::current().record("payment_id", format!("{}", validate_result.payment_id));

    let feature_config = core_utils::get_feature_config(state, &platform, dimensions).await;

    let operations::GetTrackerResponse {
        operation,
        customer_details,
        mut payment_data,
        business_profile,
        mandate_type: _,
    } = operation
        .to_get_tracker()?
        .get_trackers(
            state,
            &validate_result.payment_id,
            &req,
            &platform,
            auth_flow,
            operations::PaymentFlowKind::Standard,
            &header_payload,
            operations::PaymentMethodFetchData::default(),
            dimensions,
            None,
            profile_id_from_auth_layer.as_ref(),
        )
        .await?;
    let dimensions = dimensions.with_profile_id(business_profile.get_id().clone());

    validate_for_proxy_payment(
        state,
        &payment_data,
        &dimensions,
        &payment_data.get_payment_intent().payment_id,
    )
    .await?;

    core_utils::validate_profile_id_from_auth_layer(
        profile_id_from_auth_layer,
        &payment_data.get_payment_intent().clone(),
    )?;

    common_utils::fp_utils::when(
        !should_call_connector(&operation, &payment_data, call_connector_action.clone()),
        || {
            Err(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration).attach_printable(format!(
            "Nti and card details based mit flow is not support for this {operation:?} payment operation"
        ))
        },
    )?;

    let connector_choice = operation
        .to_domain()?
        .get_connector(
            platform.get_processor(),
            &state.clone(),
            &req,
            payment_data.get_payment_intent(),
        )
        .await?;

    let dimensions = Dimensions::new()
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_profile_id(business_profile.get_id().clone());

    let connector = set_eligible_connector_for_proxy_in_payment_data(
        state,
        &business_profile,
        platform.get_processor().get_key_store(),
        &dimensions,
        &mut payment_data,
        connector_choice,
    )
    .await?;

    let should_add_task_to_process_tracker = should_add_task_to_process_tracker(&payment_data);

    let locale = header_payload.locale.clone();

    let schedule_time = if should_add_task_to_process_tracker {
        let connector_enum = connector
            .connector
            .id()
            .parse::<common_enums::connector_enums::Connector>()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid connector name")?;
        let dimensions = Dimensions::new()
            .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
            .with_connector(connector_enum);
        payment_sync::get_sync_process_schedule_time(
            &*state.store,
            state.superposition_service.as_ref(),
            &dimensions,
            0,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while getting process schedule time")?
    } else {
        None
    };

    let (operation, customer) = operation
        .to_domain()?
        .get_or_create_customer_details(
            state,
            &mut payment_data,
            customer_details,
            platform.get_provider(),
            platform.get_initiator(),
            &dimensions,
            None,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;
    let (router_data, mca) = proxy_for_call_connector_service(
        state,
        req_state.clone(),
        &platform,
        connector.clone(),
        &operation,
        &mut payment_data,
        call_connector_action.clone(),
        &validate_result,
        schedule_time,
        header_payload.clone(),
        &business_profile,
        return_raw_connector_response,
    )
    .await?;

    let op_ref = &operation;
    let should_trigger_post_processing_flows = is_operation_confirm(&operation);

    let operation = Box::new(PaymentResponse);

    let connector_http_status_code = router_data.connector_http_status_code;
    let external_latency = router_data.external_latency;

    add_connector_http_status_code_metrics(connector_http_status_code);

    #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
    let routable_connectors =
        convert_connector_data_to_routable_connectors(&[connector.clone().into()])
            .map_err(|e| logger::error!(routable_connector_error=?e))
            .unwrap_or_default();

    let router_data_for_pm_mandate = router_data.clone();
    let mut payment_data = operation
        .to_post_update_tracker()?
        .update_tracker(
            state,
            platform.get_processor(),
            platform.get_provider(),
            customer.as_ref(),
            payment_data,
            router_data,
            &locale,
            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
            routable_connectors,
            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
            &business_profile,
            &dimensions.without_profile_id(),
        )
        .await?;

    operation
        .to_post_update_tracker()?
        .update_pm_and_mandate(
            state,
            platform.get_provider(),
            platform.get_initiator(),
            &payment_data,
            &router_data_for_pm_mandate,
            &feature_config,
        )
        .await?;

    if should_trigger_post_processing_flows {
        complete_postprocessing_steps_if_required(
            state,
            platform.get_processor(),
            &business_profile,
            &mca,
            &connector,
            &mut payment_data,
            op_ref,
            Some(header_payload.clone()),
        )
        .await?;
    }

    let cloned_payment_data = payment_data.clone();

    utils::trigger_payments_webhook(
        &platform,
        business_profile,
        cloned_payment_data,
        state,
        operation,
    )
    .await
    .map_err(|error| logger::warn!(payments_outgoing_webhook_error=?error))
    .ok();

    Ok((
        payment_data,
        req,
        connector_http_status_code,
        external_latency,
    ))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn proxy_for_payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    get_tracker_response: operations::GetTrackerResponse<D>,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<(D, Req, Option<u16>, Option<u128>)>
where
    F: Send + Clone + Sync,
    Req: Send + Sync + Authenticate,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    // Get the trackers related to track the state of the payment
    let operations::GetTrackerResponse { mut payment_data } = get_tracker_response;
    // consume the req merchant_connector_id and set it in the payment_data
    let connector = operation
        .to_domain()?
        .perform_routing(&platform, &profile, state, &mut payment_data)
        .await?;

    let payment_data = match connector {
        ConnectorCallType::PreDetermined(connector_data) => {
            let router_data = proxy_for_call_connector_service(
                state,
                req_state.clone(),
                &platform,
                connector_data.connector_data.clone(),
                &operation,
                &mut payment_data,
                call_connector_action.clone(),
                header_payload.clone(),
                &profile,
                return_raw_connector_response,
            )
            .await?;

            add_connector_http_status_code_metrics(router_data.connector_http_status_code);

            let payments_response_operation = Box::new(PaymentResponse);

            payments_response_operation
                .to_post_update_tracker()?
                .update_tracker(
                    state,
                    platform.get_processor(),
                    platform.get_initiator(),
                    payment_data,
                    router_data,
                )
                .await?
        }
        ConnectorCallType::Retryable(vec) => todo!(),
        ConnectorCallType::SessionMultiple(vec) => todo!(),
        ConnectorCallType::Skip => payment_data,
    };

    Ok((payment_data, req, None, None))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn external_vault_proxy_for_payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    get_tracker_response: operations::GetTrackerResponse<D>,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<(D, Req, Option<u16>, Option<u128>)>
where
    F: Send + Clone + Sync,
    Req: Send + Sync + Authenticate,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    // Get the trackers related to track the state of the payment
    let operations::GetTrackerResponse { mut payment_data } = get_tracker_response;

    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let (_operation, customer) = operation
        .to_domain()?
        .get_customer_details(
            state,
            &mut payment_data,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;

    operation
        .to_domain()?
        .create_or_fetch_payment_method(state, &platform, &profile, &mut payment_data)
        .await?;

    // consume the req merchant_connector_id and set it in the payment_data
    let connector = operation
        .to_domain()?
        .perform_routing(&platform, &profile, state, &mut payment_data)
        .await?;

    let payment_data = match connector {
        ConnectorCallType::PreDetermined(connector_data) => {
            let (mca_type_details, external_vault_mca_type_details, _updated_customer, router_data) =
                call_connector_service_prerequisites_for_external_vault_proxy(
                    state,
                    req_state.clone(),
                    &platform,
                    connector_data.connector_data.clone(),
                    &operation,
                    &mut payment_data,
                    &customer,
                    call_connector_action.clone(),
                    None,
                    header_payload.clone(),
                    None,
                    &profile,
                    false,
                    false, //should_retry_with_pan is set to false in case of PreDetermined ConnectorCallType
                    req.should_return_raw_response(),
                )
                .await?;

            let router_data = call_unified_connector_service_for_external_proxy(
                state,
                req_state.clone(),
                platform.get_processor(),
                &connector_data.connector_data,
                &operation,
                &mut payment_data,
                &call_connector_action,
                header_payload.clone(),
                #[cfg(feature = "frm")]
                None,
                &profile,
                mca_type_details,
                external_vault_mca_type_details,
                router_data,
                &dimensions,
            )
            .await?;

            // update payment method if its a successful transaction
            if router_data.status.is_success() {
                operation
                    .to_domain()?
                    .update_payment_method(state, &platform, &mut payment_data)
                    .await;
            }

            let payments_response_operation = Box::new(PaymentResponse);

            payments_response_operation
                .to_post_update_tracker()?
                .update_tracker(
                    state,
                    platform.get_processor(),
                    platform.get_initiator(),
                    payment_data,
                    router_data,
                )
                .await?
        }
        ConnectorCallType::Retryable(_) => todo!(),
        ConnectorCallType::SessionMultiple(_) => todo!(),
        ConnectorCallType::Skip => payment_data,
    };

    Ok((payment_data, req, None, None))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn payments_intent_operation_core<F, Req, Op, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResult<(D, Req, Option<domain::Customer>)>
where
    F: Send + Clone + Sync,
    Req: Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    tracing::Span::current().record(
        "merchant_id",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
    );

    let _validate_result = operation
        .to_validate_request()?
        .validate_request(&req, &platform)?;

    tracing::Span::current().record("global_payment_id", payment_id.get_string_repr());

    let operations::GetTrackerResponse { mut payment_data } = operation
        .to_get_tracker()?
        .get_trackers(
            state,
            &payment_id,
            &req,
            &platform,
            &profile,
            &header_payload,
        )
        .await?;

    let (_operation, customer) = operation
        .to_domain()?
        .get_customer_details(
            state,
            &mut payment_data,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;

    let dimensions = dimensions.with_profile_id(profile.get_id().clone());
    let (_operation, payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            state,
            req_state,
            platform.get_processor(),
            payment_data,
            None,
            header_payload,
            &dimensions.without_profile_id(),
        )
        .await?;

    Ok((payment_data, req, customer))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn payments_attempt_operation_core<F, Req, Op, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResult<(D, Req, Option<domain::Customer>)>
where
    F: Send + Clone + Sync,
    Req: Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    tracing::Span::current().record(
        "merchant_id",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
    );

    let dimensions = Dimensions::new()
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_profile_id(profile.get_id().clone());

    let _validate_result = operation
        .to_validate_request()?
        .validate_request(&req, &platform)?;

    tracing::Span::current().record("global_payment_id", payment_id.get_string_repr());

    let operations::GetTrackerResponse { mut payment_data } = operation
        .to_get_tracker()?
        .get_trackers(
            state,
            &payment_id,
            &req,
            &platform,
            &profile,
            &header_payload,
        )
        .await?;

    let (_operation, customer) = operation
        .to_domain()?
        .get_customer_details(
            state,
            &mut payment_data,
            platform.get_processor().get_key_store(),
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;

    let (_operation, payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            state,
            req_state,
            platform.get_processor(),
            payment_data,
            None,
            header_payload,
            &dimensions.without_profile_id(),
        )
        .await?;

    Ok((payment_data, req, customer))
}

#[instrument(skip_all)]
#[cfg(feature = "v1")]
pub async fn call_decision_manager<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    _business_profile: &domain::Profile,
    payment_data: &D,
) -> RouterResult<Option<enums::AuthenticationType>>
where
    F: Clone,
    D: OperationSessionGetters<F>,
{
    let setup_mandate = payment_data.get_setup_mandate();
    let payment_method_data = payment_data.get_payment_method_data();
    let payment_dsl_data = core_routing::PaymentsDslInput::new(
        setup_mandate,
        payment_data.get_payment_attempt(),
        payment_data.get_payment_intent(),
        payment_method_data,
        payment_data.get_address(),
        payment_data.get_recurring_details(),
        payment_data.get_currency(),
    );
    let algorithm_ref: api::routing::RoutingAlgorithmRef = processor
        .get_account()
        .routing_algorithm
        .clone()
        .map(|val| val.parse_value("routing algorithm"))
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Could not decode the routing algorithm")?
        .unwrap_or_default();

    let output = Box::pin(perform_decision_management(
        state,
        algorithm_ref,
        processor.get_account().get_id(),
        &payment_dsl_data,
    ))
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Could not decode the conditional config")?;
    Ok(payment_dsl_data
        .payment_attempt
        .authentication_type
        .or(output.override_3ds))
}

// TODO: Move to business profile surcharge column
#[instrument(skip_all)]
#[cfg(feature = "v2")]
pub fn call_decision_manager<F>(
    state: &SessionState,
    record: common_types::payments::DecisionManagerRecord,
    payment_data: &PaymentConfirmData<F>,
) -> RouterResult<Option<enums::AuthenticationType>>
where
    F: Clone,
{
    let payment_method_data = payment_data.get_payment_method_data();
    let payment_dsl_data = core_routing::PaymentsDslInput::new(
        None,
        payment_data.get_payment_attempt(),
        payment_data.get_payment_intent(),
        payment_method_data,
        payment_data.get_address(),
        None,
        payment_data.get_currency(),
    );

    let output = perform_decision_management(record, &payment_dsl_data)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Could not decode the conditional config")?;

    Ok(output.override_3ds)
}

#[cfg(feature = "v2")]
#[instrument(skip_all)]
async fn populate_surcharge_details<F>(
    state: &SessionState,
    payment_data: &mut PaymentData<F>,
) -> RouterResult<()>
where
    F: Send + Clone,
{
    todo!()
}

#[cfg(feature = "v1")]
#[derive(Clone, Copy, Debug)]
enum ExternalSurchargeAction {
    Skip,
    LoadEligibilityResult,
    CalculateInline,
}

#[cfg(feature = "v1")]
impl ExternalSurchargeAction {
    fn from_payment_data<F, D>(business_profile: &domain::Profile, payment_data: &D) -> Self
    where
        F: Send + Clone,
        D: OperationSessionGetters<F>,
    {
        let payment_intent = payment_data.get_payment_intent();
        let is_mit = payment_intent.off_session == Some(true);
        match (payment_intent.get_surcharge_mode(business_profile), is_mit) {
            // CIT always refreshes from eligibility, including when the attempt has details.
            (Some(SurchargeMode::External), false) => Self::LoadEligibilityResult,
            (Some(SurchargeMode::External), true) => {
                if payment_data
                    .get_payment_attempt()
                    .external_surcharge_details
                    .as_ref()
                    .and_then(common_types::payments::ExternalSurchargeDetails::usable_connector_id)
                    .is_some()
                {
                    Self::Skip
                } else {
                    Self::CalculateInline
                }
            }
            // Failed eligibility disables the fee but its cached error must still be loaded.
            (None, false)
                if business_profile
                    .surcharge_connector_details
                    .as_ref()
                    .and_then(|details| details.surcharge_connector_id.as_ref())
                    .is_some() =>
            {
                Self::LoadEligibilityResult
            }
            _ => Self::Skip,
        }
    }
}

/// Prepare the amount and calculation details before the routing DSL reads the attempt.
#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn populate_external_surcharge_details<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_data: &mut D,
) -> RouterResult<()>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync,
{
    if payment_data
        .get_payment_intent()
        .is_settlement_conclusion_applied()
    {
        return Ok(());
    }

    let action = ExternalSurchargeAction::from_payment_data(business_profile, payment_data);
    let details = match action {
        ExternalSurchargeAction::Skip => return Ok(()),
        ExternalSurchargeAction::LoadEligibilityResult => {
            load_eligibility_surcharge(state, payment_data).await
        }
        ExternalSurchargeAction::CalculateInline => {
            compute_mit_external_surcharge(state, processor, business_profile, payment_data).await
        }
    };

    if details.is_none() {
        logger::debug!(
            ?action,
            "external surcharge not populated at pre-routing preload; routing DSL will see 0"
        );
    }
    apply_external_surcharge_result(payment_data, details);
    Ok(())
}

#[cfg(feature = "v1")]
fn apply_external_surcharge_result<F, D>(
    payment_data: &mut D,
    details: Option<common_types::payments::ExternalSurchargeDetails>,
) where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    let mut attempt = payment_data.get_payment_attempt().clone();
    attempt
        .net_amount
        .set_external_surcharge_amount(details.as_ref().and_then(|details| {
            details
                .usable_connector_id()
                .map(|_| details.external_surcharge_amount)
        }));
    attempt.external_surcharge_details = match details {
        Some(details) => Some(details),
        // Expired or mismatched quotes must not leave a stale fee on the attempt.
        // Preserve any existing error so the response can still explain the failure.
        None => attempt
            .external_surcharge_details
            .filter(common_types::payments::ExternalSurchargeDetails::has_error),
    };
    payment_data.set_payment_attempt(attempt);
}

#[cfg(feature = "v1")]
fn cached_surcharge_to_attempt_details(
    cached: hyperswitch_domain_models::router_request_types::ExternalSurchargeDetails,
) -> common_types::payments::ExternalSurchargeDetails {
    common_types::payments::ExternalSurchargeDetails {
        external_surcharge_id: cached.external_surcharge_id,
        external_surcharge_amount: cached.surcharge_amount,
        surcharge_percentage:
            common_types::payments::ExternalSurchargeDetails::decimal_percentage_from_f64(
                cached.surcharge_percentage,
            ),
        sale_notified: false,
        error_details: cached.error_details,
    }
}

// Populates internal surcharge on the payment attempt. External surcharge is prepared
// by populate_external_surcharge_details before choose_connector.
#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn populate_surcharge_details<F, D>(
    state: &SessionState,
    business_profile: &domain::Profile,
    payment_data: &mut D,
) -> RouterResult<()>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync,
{
    if payment_data
        .get_payment_intent()
        .is_settlement_conclusion_applied()
    {
        return Ok(());
    }

    if payment_data
        .get_payment_intent()
        .get_surcharge_mode(business_profile)
        != Some(SurchargeMode::Internal)
    {
        return Ok(());
    }

    if let Some(attempt_surcharge) = payment_data.get_payment_attempt().get_surcharge_details() {
        let surcharge_details =
            types::SurchargeDetails::from((&attempt_surcharge, payment_data.get_payment_attempt()));
        payment_data.set_surcharge_details(Some(surcharge_details));
        return Ok(());
    }

    let surcharge_details = resolve_internal_surcharge_from_dss(state, payment_data).await?;
    let mut attempt = payment_data.get_payment_attempt().clone();
    attempt
        .net_amount
        .set_surcharge_details(surcharge_details.clone());
    payment_data.set_payment_attempt(attempt);
    payment_data.set_surcharge_details(surcharge_details);
    Ok(())
}

// MIT off-session: compute external surcharge inline via UCS. Decodes the saved-PM billing
#[cfg(feature = "v1")]
async fn compute_mit_external_surcharge<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_data: &D,
) -> Option<common_types::payments::ExternalSurchargeDetails>
where
    F: Send + Clone,
    D: OperationSessionGetters<F>,
{
    let saved_pm_billing = payment_data
        .get_payment_method_info()
        .and_then(|pm| pm.payment_method_billing_address.clone())
        .and_then(|encryptable| {
            let value = encryptable.into_inner().expose();
            match value.parse_value::<hyperswitch_domain_models::address::Address>(
                "payment_method_billing_address",
            ) {
                Ok(address) => Some(address),
                Err(err) => {
                    logger::warn!(
                        error=?err,
                        "MIT confirm: failed to parse saved payment_method_billing_address"
                    );
                    None
                }
            }
        });
    // Request-side PM billing wins; saved-PM billing is the fallback.
    let mit_billing = payment_data
        .get_address()
        .get_payment_method_billing()
        .or(saved_pm_billing.as_ref());
    calculate_mit_external_surcharge(
        state,
        processor,
        business_profile,
        payment_data.get_payment_intent(),
        payment_data.get_payment_attempt(),
        payment_data.get_payment_method_data(),
        mit_billing,
    )
    .await
}

// CIT external surcharge: read whatever /eligibility cached in Redis, if any.
#[cfg(feature = "v1")]
async fn load_eligibility_surcharge<F, D>(
    state: &SessionState,
    payment_data: &D,
) -> Option<common_types::payments::ExternalSurchargeDetails>
where
    F: Send + Clone,
    D: OperationSessionGetters<F>,
{
    let payment_attempt = payment_data.get_payment_attempt();
    load_external_surcharge_from_redis(state, payment_attempt)
        .await
        .filter(|external| {
            external.matches_payment_method(
                payment_attempt.payment_method,
                payment_attempt.payment_method_type,
            ) && (payment_data
                .get_payment_intent()
                .external_surcharge_applicable
                .unwrap_or(false)
                || external.error_details.is_some())
        })
        .map(cached_surcharge_to_attempt_details)
}

#[cfg(feature = "v1")]
async fn resolve_internal_surcharge_from_dss<F, D>(
    state: &SessionState,
    payment_data: &D,
) -> RouterResult<Option<types::SurchargeDetails>>
where
    F: Send + Clone,
    D: OperationSessionGetters<F>,
{
    logger::debug!("payment_intent.surcharge_applicable = true");
    let payment_method_type_option = payment_data.get_payment_attempt().payment_method_type;
    let raw_card_key = payment_data
        .get_payment_method_data()
        .and_then(|payment_method_data| {
            helpers::get_key_params_for_surcharge_details(
                payment_method_data,
                payment_method_type_option,
            )
        })
        .map(|(payment_method, payment_method_type, card_network)| {
            types::SurchargeKey::PaymentMethodData(
                payment_method,
                payment_method_type,
                card_network,
            )
        });
    let saved_card_key = payment_data
        .get_token()
        .map(|token| types::SurchargeKey::Token(token.to_string()));

    let surcharge_key = raw_card_key
        .or(saved_card_key)
        .get_required_value("payment_method_data or payment_token")?;
    logger::debug!(surcharge_key_confirm =? surcharge_key);

    match types::SurchargeMetadata::get_individual_surcharge_detail_from_redis(
        state,
        surcharge_key,
        &payment_data.get_payment_attempt().attempt_id,
    )
    .await
    {
        Ok(surcharge_details) => Ok(Some(surcharge_details)),
        Err(err) if err.current_context() == &RedisError::NotFound => Ok(None),
        Err(err) => Err(err).change_context(errors::ApiErrorResponse::InternalServerError),
    }
}

#[cfg(feature = "v1")]
async fn load_external_surcharge_from_redis(
    state: &SessionState,
    payment_attempt: &storage::PaymentAttempt,
) -> Option<hyperswitch_domain_models::router_request_types::ExternalSurchargeDetails> {
    let redis_key = payment_attempt
        .payment_id
        .get_external_surcharge_redis_key(&payment_attempt.merchant_id);
    let redis_conn = match state.store.get_redis_conn() {
        Ok(conn) => conn,
        Err(err) => {
            logger::warn!(error=?err, "Could not get redis conn to fetch external surcharge");
            return None;
        }
    };
    match redis_conn
        .get_and_deserialize_key::<hyperswitch_domain_models::router_request_types::ExternalSurchargeDetails>(
            &redis_key.as_str().into(),
            "ExternalSurchargeDetails",
        )
        .await
    {
        Ok(surcharge) => {
            logger::info!(
                payment_id = %payment_attempt.payment_id.get_string_repr(),
                "Loaded external surcharge from Redis for confirm"
            );
            Some(surcharge)
        }
        Err(err) => {
            if matches!(err.current_context(), RedisError::NotFound) {
                logger::info!(
                    payment_id = %payment_attempt.payment_id.get_string_repr(),
                    "confirm: no external surcharge found in Redis; proceeding without surcharge"
                );
            } else {
                logger::warn!(error=?err, "Failed to fetch external surcharge from Redis");
            }
            None
        }
    }
}

/// Calculates the total installment interest to be added to the order amount.
#[cfg(feature = "v1")]
pub fn calculate_installment_interest(
    order_amount: MinorUnit,
    interest_rate: common_types::payments::InstallmentInterestRate,
    number_of_installments: std::num::NonZeroU8,
) -> RouterResult<MinorUnit> {
    interest_rate
        .calculate_emi_interest(order_amount, number_of_installments)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to calculate installment interest")
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
fn populate_installment_details<F>(payment_data: &mut PaymentData<F>) -> RouterResult<()>
where
    F: Send + Clone,
{
    if let Some(selected_installment) = payment_data.payment_attempt.installment_data.clone() {
        // Customer sent installment_data but merchant never configured installment_options
        let installment_options = payment_data
            .payment_intent
            .installment_options
            .as_ref()
            .ok_or_else(|| {
                report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Installment options are not configured for this payment".to_string(),
                })
            })?;

        if let Some(payment_method) = &payment_data.payment_attempt.payment_method.clone() {
            let installment_option_data = installment_options
                .iter()
                .find(|opt| opt.payment_method == *payment_method)
                .and_then(|option| {
                    option.installments.iter().find(|data| {
                        data.number_of_installments
                            .contains(selected_installment.number_of_installments)
                            && data.billing_frequency == selected_installment.billing_frequency
                    })
                })
                .ok_or_else(|| {
                    report!(errors::ApiErrorResponse::InvalidRequestData {
                        message: format!(
                            "No installment plan found for {} installments with {:?} billing frequency",
                            selected_installment.number_of_installments,
                            selected_installment.billing_frequency,
                        ),
                    })
                })?;

            let total_interest = calculate_installment_interest(
                payment_data.payment_attempt.net_amount.get_order_amount(),
                installment_option_data.interest_rate,
                selected_installment.number_of_installments,
            )?;

            payment_data
                .payment_attempt
                .net_amount
                .set_installment_interest(Some(total_interest));

            if let Some(installment_data) = payment_data.payment_attempt.installment_data.as_mut() {
                installment_data.installment_interest = Some(total_interest);
            }
        }
    }

    Ok(())
}

#[inline]
pub fn get_connector_data(
    connectors: &mut IntoIter<api::ConnectorRoutingData>,
) -> RouterResult<api::ConnectorRoutingData> {
    connectors
        .next()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Connector not found in connectors iterator")
}

#[cfg(feature = "v1")]
pub fn get_connector_with_networks(
    connectors: &mut IntoIter<api::ConnectorRoutingData>,
) -> Option<(api::ConnectorData, enums::CardNetwork)> {
    connectors.find_map(|connector| {
        connector
            .network
            .map(|network| (connector.connector_data, network))
    })
}

#[cfg(feature = "v1")]
fn get_connector_data_with_routing_decision(
    connectors: &mut IntoIter<api::ConnectorRoutingData>,
    business_profile: &domain::Profile,
    debit_routing_output_optional: Option<api_models::open_router::DebitRoutingOutput>,
) -> RouterResult<(
    api::ConnectorData,
    Option<routing_helpers::RoutingDecisionData>,
)> {
    if business_profile.is_debit_routing_enabled && debit_routing_output_optional.is_some() {
        if let Some((data, card_network)) = get_connector_with_networks(connectors) {
            let debit_routing_output =
                debit_routing_output_optional.get_required_value("debit routing output")?;
            let routing_decision =
                routing_helpers::RoutingDecisionData::get_debit_routing_decision_data(
                    card_network,
                    Some(debit_routing_output),
                );
            return Ok((data, Some(routing_decision)));
        }
    }

    Ok((get_connector_data(connectors)?.connector_data, None))
}

#[cfg(feature = "v2")]
#[instrument(skip_all)]
pub async fn call_surcharge_decision_management_for_session_flow(
    _state: &SessionState,
    _processor: &domain::Processor,
    _payment_attempt: &storage::PaymentAttempt,
    _payment_intent: &storage::PaymentIntent,
    _billing_address: Option<hyperswitch_domain_models::address::Address>,
    _session_connector_data: &[api::SessionConnectorData],
) -> RouterResult<Option<api::SessionSurchargeDetails>> {
    todo!()
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn call_surcharge_decision_management_for_session_flow(
    state: &SessionState,
    processor: &domain::Processor,
    _business_profile: &domain::Profile,
    payment_attempt: &storage::PaymentAttempt,
    payment_intent: &storage::PaymentIntent,
    billing_address: Option<hyperswitch_domain_models::address::Address>,
    session_connector_data: &api::SessionConnectorDatas,
) -> RouterResult<Option<api::SessionSurchargeDetails>> {
    if payment_intent.is_settlement_conclusion_applied() {
        return Ok(None);
    }

    if let Some(surcharge_amount) = payment_attempt.net_amount.get_surcharge_amount() {
        Ok(Some(api::SessionSurchargeDetails::PreDetermined(
            types::SurchargeDetails {
                original_amount: payment_attempt.net_amount.get_order_amount(),
                surcharge: Surcharge::Fixed(surcharge_amount),
                tax_on_surcharge: None,
                surcharge_amount,
                tax_on_surcharge_amount: payment_attempt
                    .net_amount
                    .get_tax_on_surcharge()
                    .unwrap_or_default(),
            },
        )))
    } else {
        let payment_method_type_list = session_connector_data
            .iter()
            .map(|session_connector_data| session_connector_data.payment_method_sub_type)
            .collect();

        #[cfg(feature = "v1")]
        let algorithm_ref: api::routing::RoutingAlgorithmRef = processor
            .get_account()
            .routing_algorithm
            .clone()
            .map(|val| val.parse_value("routing algorithm"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Could not decode the routing algorithm")?
            .unwrap_or_default();

        // TODO: Move to business profile surcharge column
        #[cfg(feature = "v2")]
        let algorithm_ref: api::routing::RoutingAlgorithmRef = todo!();

        let surcharge_results = Box::pin(
            surcharge_decision_configs::perform_surcharge_decision_management_for_session_flow(
                state,
                algorithm_ref,
                payment_attempt,
                payment_intent,
                billing_address,
                &payment_method_type_list,
            ),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error performing surcharge decision operation")?;

        Ok(if surcharge_results.is_empty_result() {
            None
        } else {
            Some(api::SessionSurchargeDetails::Calculated(surcharge_results))
        })
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
async fn handle_pm_and_mandate_post_update<F, R, Op, D>(
    state: &SessionState,
    operation: &Op,
    router_data: &RouterData<F, R, router_types::PaymentsResponseData>,
    platform: &domain::Platform,
    payment_data: &mut D,
    business_profile: &domain::Profile,
    request_payment_method_data: Option<api_models::payments::PaymentMethodData>,
    feature_config: &core_utils::FeatureConfig,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
) -> CustomResult<(), errors::ApiErrorResponse>
where
    F: Clone + Send + Sync,
    R: Send,
    D: OperationSessionGetters<F> + Send + Sync,
    Op: Operation<F, R, Data = D> + Send + Sync,
{
    // Log the inputs of the modular-vs-legacy decision so a wrong branch is diagnosable:
    // the feature flag, the payment method's version and the modular/legacy modification
    // timestamps are everything `should_use_modular_pm_path` looks at.
    let pm_decision_inputs = payment_data
        .get_payment_method_info()
        .map(|pm| (pm.version, pm.compatibility_updated_at, pm.last_modified));
    logger::info!(
        payment_id = ?payment_data.get_payment_attempt().payment_id,
        is_payment_method_modular_allowed = feature_config.is_payment_method_modular_allowed,
        payment_method_decision_inputs = ?pm_decision_inputs,
        "resolving modular vs legacy payment method update path"
    );

    if payment_data.get_payment_method_info().map_or(
        feature_config.is_payment_method_modular_allowed,
        |pm| {
            feature_config.should_use_modular_pm_path(
                Some(pm.version),
                pm.compatibility_updated_at,
                Some(pm.last_modified),
            )
        },
    ) {
        logger::info!(
            payment_id = ?payment_data.get_payment_attempt().payment_id,
            "Modular payment method path selected; calling update_modular_pm_and_mandate"
        );

        let domain_payment_method_data =
            request_payment_method_data.map(domain::PaymentMethodData::from);

        operation
            .to_post_update_tracker()?
            .update_modular_pm_and_mandate(
                state,
                router_data,
                platform,
                payment_data,
                business_profile,
                domain_payment_method_data.as_ref(),
                dimensions,
            )
            .await?;
    } else {
        // Reached when the flag is off, the timestamps favour legacy, or there is no
        // payment_method_info at all — the decision-inputs log above disambiguates.
        logger::info!(
            payment_id = ?payment_data.get_payment_attempt().payment_id,
            "Legacy payment method path selected; calling save_pm_and_mandate"
        );
        operation
            .to_post_update_tracker()?
            .save_pm_and_mandate(
                state,
                router_data,
                platform,
                payment_data,
                business_profile,
                dimensions,
            )
            .await?;
    }

    Ok(())
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn payments_core<F, Res, Req, Op, FData, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    operation: Op,
    req: Req,
    auth_flow: services::AuthFlow,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    eligible_connectors: Option<Vec<enums::Connector>>,
    header_payload: HeaderPayload,
    payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync + Debug + 'static,
    FData: Send + Sync + Clone + router_types::Capturable + 'static + serde::Serialize,
    Op: Operation<F, Req, Data = D> + Send + Sync + Clone,
    Req: Debug + Authenticate + Clone,
    D: OperationSessionGetters<F>
        + OperationSessionSetters<F>
        + PreviousDbRecords
        + Send
        + Sync
        + Clone,
    Res: transformers::ToResponse<F, D, Op>,
    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
{
    let eligible_routable_connectors = eligible_connectors.map(|connectors| {
        connectors
            .into_iter()
            .flat_map(|c| c.foreign_try_into())
            .collect()
    });
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
    let (payment_data, _req, connector_http_status_code, external_latency) =
        payments_operation_core::<_, _, _, _, _>(
            &state,
            req_state,
            &platform,
            profile_id,
            operation.clone(),
            req,
            call_connector_action,
            shadow_ucs_call_connector_action,
            auth_flow,
            eligible_routable_connectors,
            header_payload.clone(),
            &dimensions,
            payment_pre_fetched_info,
        )
        .await?;

    Res::generate_response_with_callbacks(
        &state,
        payment_data,
        auth_flow,
        operation,
        connector_http_status_code,
        external_latency,
        header_payload.x_hs_latency,
        &platform,
    )
    .await
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn proxy_for_payments_core<F, Res, Req, Op, FData, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    operation: Op,
    req: Req,
    auth_flow: services::AuthFlow,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync,
    FData: Send + Sync + Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync + Clone,
    Req: Debug + Authenticate + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    Res: transformers::ToResponse<F, D, Op>,
    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
{
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
    let (payment_data, _req, connector_http_status_code, external_latency) =
        proxy_for_payments_operation_core::<_, _, _, _, _>(
            &state,
            req_state,
            platform.clone(),
            profile_id,
            operation.clone(),
            req,
            call_connector_action,
            auth_flow,
            header_payload.clone(),
            return_raw_connector_response,
            &dimensions,
        )
        .await?;

    Res::generate_response_with_callbacks(
        &state,
        payment_data,
        auth_flow,
        operation,
        connector_http_status_code,
        external_latency,
        header_payload.x_hs_latency,
        &platform,
    )
    .await
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[instrument(skip_all, fields(payment_id, merchant_id))]
pub async fn external_vault_proxy_for_payments_operation_core<F, Req, Op, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<id_type::ProfileId>,
    operation: Op,
    req: Req,
    call_connector_action: CallConnectorAction,
    auth_flow: services::AuthFlow,
    eligible_connectors: Option<Vec<enums::RoutableConnectors>>,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
    dimensions: DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<(D, Req, Option<u16>, Option<u128>)>
where
    F: Send + Clone + Sync + 'static,
    Req: Authenticate + Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector: services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>
        + Send
        + Sync,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
    FData: Send + Sync + Clone,
{
    let operation: BoxedOperation<'_, F, Req, D> = Box::new(operation);

    tracing::Span::current().record(
        "merchant_id",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
    );
    let (operation, validate_result) = operation
        .to_validate_request()?
        .validate_request(&req, platform.get_processor())?;

    tracing::Span::current().record("payment_id", format!("{}", validate_result.payment_id));

    // #[cfg(feature = "pm_modular")]
    let feature_config = core_utils::get_feature_config(state, &platform, &dimensions).await;

    let payment_method_info = operation
        .to_domain()?
        .fetch_payment_method(
            state,
            &req,
            &platform,
            &feature_config,
            profile_id_from_auth_layer.as_ref(),
            None,
        )
        .await?;

    let operations::GetTrackerResponse {
        operation,
        customer_details,
        mut payment_data,
        business_profile,
        mandate_type,
    } = Box::pin(operation.to_get_tracker()?.get_trackers(
        state,
        &validate_result.payment_id,
        &req,
        &platform,
        auth_flow,
        operations::PaymentFlowKind::ExternalVaultProxy,
        &header_payload,
        payment_method_info,
        &dimensions,
        None,
        profile_id_from_auth_layer.as_ref(),
    ))
    .await?;
    let dimensions = dimensions.with_profile_id(business_profile.get_id().clone());

    core_utils::validate_profile_id_from_auth_layer(
        profile_id_from_auth_layer,
        &payment_data.get_payment_intent().clone(),
    )?;

    // Routing parity with `payments_operation_core` (minus debit routing): resolve the connector
    // call type via `choose_connector` instead of the proxy-specific eligibility helper.
    let (connector, _) = choose_connector(
        &operation,
        state,
        &req,
        platform.get_processor(),
        &business_profile,
        &feature_config,
        &mut payment_data,
        eligible_connectors.as_ref(),
        mandate_type,
        &dimensions,
        call_connector_action.clone(),
        // The customer is fetched after connector selection in this flow.
        None,
    )
    .await?;

    let locale = header_payload.locale.clone();

    let (operation, customer) = operation
        .to_domain()?
        .get_or_create_customer_details(
            state,
            &mut payment_data,
            customer_details,
            platform.get_provider(),
            platform.get_initiator(),
            &dimensions,
            None,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
        .attach_printable("Failed while fetching/creating customer")?;

    operation
        .to_domain()?
        .create_payment_method(
            state,
            &req,
            &platform,
            &mut payment_data,
            customer.as_ref(),
            &business_profile,
            &feature_config,
        )
        .await?;

    tokenize_in_router_when_external_authentication_proxy(
        state,
        &mut payment_data,
        &business_profile,
        platform.get_processor().get_key_store(),
    )
    .await?;

    // Dispatch external 3DS (Netcetera-over-VGS) pre-/post-authentication if eligible, exactly
    // the same trait hook `payments_operation_core` dispatches for the normal flow — never a
    // free function called directly. `should_continue_confirm_transaction=false` means either a
    // challenge is pending (SDK must drive `/3ds/authentication` next) or authentication failed;
    // either way the connector must not be called this round.
    let mut should_continue_confirm_transaction = true;
    if let Some(connector_call_type) = connector.as_ref() {
        operation
            .to_domain()?
            .call_external_three_ds_authentication_if_eligible(
                state,
                &mut payment_data,
                &mut should_continue_confirm_transaction,
                connector_call_type,
                &business_profile,
                platform.get_processor(),
                platform.get_initiator(),
                mandate_type,
            )
            .await?;
    }

    let (payment_data, connector_http_status_code, external_latency) =
        if should_continue_confirm_transaction {
            // Dispatch on the resolved connector call type, mirroring `payments_operation_core`: the
            // prerequisites and the unified-connector-service decision both happen inside the match arm.
            // The external vault proxy flow currently supports only a single, predetermined connector.
            let (connector, merchant_connector_account, router_data) = match connector {
                Some(ConnectorCallType::PreDetermined(connector_routing_data)) => {
                    let connector = connector_routing_data.connector_data;

                    // `choose_connector` does not persist the chosen connector in the payment attempt for
                    // this flow, so set it explicitly — the confirm update tracker reads it back.
                    payment_data.set_connector_in_payment_attempt(Some(
                        connector.connector_name.to_string(),
                    ));

                    let (
                        merchant_connector_account,
                        external_vault_merchant_connector_account,
                        router_data,
                    ) = call_connector_service_prerequisites_for_external_vault_proxy_v1(
                        state,
                        &platform,
                        &mut payment_data,
                        &connector,
                        &business_profile,
                        header_payload.clone(),
                    )
                    .await?;

                    let router_data =
                        decide_unified_connector_service_call_for_external_vault_proxy_v1(
                            state,
                            req_state.clone(),
                            &platform,
                            &operation,
                            &mut payment_data,
                            &connector,
                            merchant_connector_account.clone(),
                            external_vault_merchant_connector_account,
                            router_data,
                            call_connector_action.clone(),
                            header_payload.clone(),
                            &business_profile,
                            &dimensions,
                            return_raw_connector_response,
                        )
                        .await?;

                    (connector, merchant_connector_account, router_data)
                }
                Some(ConnectorCallType::Retryable(connectors)) => {
                    // The proxy flow does not retry — use the first eligible connector.
                    let connector = connectors
                        .into_iter()
                        .next()
                        .ok_or_else(|| {
                            error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable(
                                    "No eligible connector resolved for external vault proxy",
                                )
                        })?
                        .connector_data;

                    // `choose_connector` does not persist the chosen connector in the payment attempt for
                    // this flow, so set it explicitly — the confirm update tracker reads it back.
                    payment_data.set_connector_in_payment_attempt(Some(
                        connector.connector_name.to_string(),
                    ));

                    let (
                        merchant_connector_account,
                        external_vault_merchant_connector_account,
                        router_data,
                    ) = call_connector_service_prerequisites_for_external_vault_proxy_v1(
                        state,
                        &platform,
                        &mut payment_data,
                        &connector,
                        &business_profile,
                        header_payload.clone(),
                    )
                    .await?;

                    let router_data =
                        decide_unified_connector_service_call_for_external_vault_proxy_v1(
                            state,
                            req_state.clone(),
                            &platform,
                            &operation,
                            &mut payment_data,
                            &connector,
                            merchant_connector_account.clone(),
                            external_vault_merchant_connector_account,
                            router_data,
                            call_connector_action.clone(),
                            header_payload.clone(),
                            &business_profile,
                            &dimensions,
                            return_raw_connector_response,
                        )
                        .await?;

                    (connector, merchant_connector_account, router_data)
                }
                Some(ConnectorCallType::SessionMultiple(_)) => return Err(error_stack::report!(
                    errors::ApiErrorResponse::InternalServerError
                )
                .attach_printable(
                    "SessionMultiple connector call type is not supported for external vault proxy",
                )),
                None => {
                    return Err(
                        error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable(
                                "No eligible connector resolved for external vault proxy",
                            ),
                    )
                }
            };

            let op_ref = &operation;
            let should_trigger_post_processing_flows = is_operation_confirm(&operation);

            let operation = Box::new(PaymentResponse);

            let connector_http_status_code = router_data.connector_http_status_code;
            let external_latency = router_data.external_latency;

            add_connector_http_status_code_metrics(connector_http_status_code);

            #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
            let routable_connectors =
                convert_connector_data_to_routable_connectors(&[connector.clone().into()])
                    .map_err(|e| logger::error!(routable_connector_error=?e))
                    .unwrap_or_default();

            let router_data_for_pm_mandate = router_data.clone();

            handle_pm_and_mandate_post_update(
                state,
                operation.as_ref(),
                &router_data_for_pm_mandate,
                &platform,
                &mut payment_data,
                &business_profile,
                req.get_payment_method_data(),
                &feature_config,
                &dimensions.without_profile_id(),
            )
            .await?;

            let mut payment_data = operation
                .to_post_update_tracker()?
                .update_tracker(
                    state,
                    platform.get_processor(),
                    platform.get_provider(),
                    customer.as_ref(),
                    payment_data,
                    router_data,
                    &locale,
                    #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                    routable_connectors,
                    #[cfg(all(feature = "dynamic_routing", feature = "v1"))]
                    &business_profile,
                    &dimensions.without_profile_id(),
                )
                .await?;

            if should_trigger_post_processing_flows {
                complete_postprocessing_steps_if_required(
                    state,
                    platform.get_processor(),
                    &business_profile,
                    &merchant_connector_account,
                    &connector,
                    &mut payment_data,
                    op_ref,
                    Some(header_payload.clone()),
                )
                .await?;
            }

            utils::trigger_payments_webhook(
                &platform,
                business_profile.clone(),
                payment_data.clone(),
                state,
                operation,
            )
            .await
            .map_err(|error| logger::warn!(payments_outgoing_webhook_error=?error))
            .ok();

            (payment_data, connector_http_status_code, external_latency)
        } else {
            let (operation, payment_data) = operation
                .to_update_tracker()?
                .update_trackers(
                    state,
                    req_state.clone(),
                    platform.get_processor(),
                    payment_data,
                    None,
                    header_payload.clone(),
                    &dimensions.without_profile_id(),
                )
                .await?;

            utils::trigger_payments_webhook(
                &platform,
                business_profile.clone(),
                payment_data.clone(),
                state,
                operation,
            )
            .await
            .map_err(|error| logger::warn!(payments_outgoing_webhook_error=?error))
            .ok();

            (payment_data, None, None)
        };

    Ok((
        payment_data,
        req,
        connector_http_status_code,
        external_latency,
    ))
}

/// Prerequisites for the external vault proxy connector call (v1): resolve the payment MCA and the
/// external vault MCA, and construct the connector router data. Mirrors the v2
/// `call_connector_service_prerequisites_for_external_vault_proxy`.
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn call_connector_service_prerequisites_for_external_vault_proxy_v1<F, FData, D>(
    state: &SessionState,
    platform: &domain::Platform,
    payment_data: &mut D,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
    header_payload: HeaderPayload,
) -> RouterResult<(
    helpers::MerchantConnectorAccountType,
    helpers::MerchantConnectorAccountType,
    RouterData<F, FData, router_types::PaymentsResponseData>,
)>
where
    F: Send + Clone + Sync,
    FData: Send + Sync + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,
{
    // Fetch the payment MCA
    let merchant_connector_account = construct_profile_id_and_get_mca(
        state,
        platform.get_processor(),
        payment_data,
        &connector.connector_name.to_string(),
        connector.merchant_connector_id.as_ref(),
        false,
    )
    .await?;

    if payment_data
        .get_payment_attempt()
        .merchant_connector_id
        .is_none()
    {
        payment_data.set_merchant_connector_id_in_attempt(merchant_connector_account.get_mca_id());
    }

    if payment_data
        .get_payment_attempt()
        .account_information
        .as_ref()
        .is_none_or(|information| information.connector_label.is_none())
    {
        payment_data.set_account_information_in_attempt(Some(
            MerchantConnectorAccountInformation {
                connector_label: merchant_connector_account.get_connector_label(),
            },
        ));
    }

    let provider_business_profile =
        helpers::resolve_provider_profile(state, platform, business_profile)
            .await
            .inspect_err(|err| {
                logger::error!(resolve_provider_profile_error=?err, "Failed to resolve provider profile for external-vault MCA lookup");
            })?;

    // Fetch the external vault MCA from the provider's business_profile
    let external_vault_mca_id = provider_business_profile
        .external_vault_details
        .get_vault_connector_id()
        .ok_or_else(|| {
            error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("external vault is not enabled for this business profile")
        })?;

    let external_vault_merchant_connector_account =
        helpers::MerchantConnectorAccountType::DbVal(Box::new(
            state
                .accounts_store
                .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                    platform.get_provider().get_account().get_id(),
                    &external_vault_mca_id,
                    platform.get_provider().get_key_store(),
                )
                .await
                .to_not_found_response(
                    errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                        id: external_vault_mca_id.get_string_repr().to_string(),
                    },
                )?,
        ));

    let vault_connector = external_vault_merchant_connector_account
        .get_connector_name()
        .and_then(|connector_name| {
            enums::VaultConnectors::try_from(connector_name)
                .inspect_err(|err| logger::warn!(?err, "unknown vault connector; omitting it"))
                .ok()
        });
    payment_data
        .get_external_vault_pmd()
        .and_then(|external_vault_pmd| {
            match external_vault_pmd {
            hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Wallet(
                wallet,
            ) => Some(wallet),
            _ => None,
        }
        })
        .zip(vault_connector)
        .map(|(wallet, vault_connector)| wallet.validate_vault_tokens(&vault_connector))
        .transpose()
        .switch()?;

    let router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            business_profile,
            &merchant_connector_account,
            None,
            Some(header_payload),
            payment_data.get_payment_attempt().payment_method,
            payment_data.get_payment_attempt().payment_method_type,
        )
        .await?;

    Ok((
        merchant_connector_account,
        external_vault_merchant_connector_account,
        router_data,
    ))
}

/// Decide and perform the external vault proxy connector call (v1): pick the execution path
/// (UCS vs direct), update trackers, add the access token, and invoke the connector. Mirrors
/// the v2 `call_unified_connector_service_for_external_proxy`.
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn decide_unified_connector_service_call_for_external_vault_proxy_v1<F, Req, FData, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    operation: &BoxedOperation<'_, F, Req, D>,
    payment_data: &mut D,
    connector: &api::ConnectorData,
    merchant_connector_account: helpers::MerchantConnectorAccountType,
    external_vault_merchant_connector_account: helpers::MerchantConnectorAccountType,
    mut router_data: RouterData<F, FData, router_types::PaymentsResponseData>,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    business_profile: &domain::Profile,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<RouterData<F, FData, router_types::PaymentsResponseData>>
where
    F: Send + Clone + Sync,
    FData: Send + Sync + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData> + Send,
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,
{
    let previous_gateway = extract_gateway_system_from_payment_intent(payment_data);

    let (execution_path, updated_state, rollout_result) = should_call_unified_connector_service(
        state,
        platform.get_processor(),
        &router_data,
        previous_gateway,
        call_connector_action.clone(),
        None,
        common_enums::TransactionType::Payment,
    )
    .await?;

    let gateway_context = gateway_context::RouterGatewayContext::from_rollout(
        platform.get_processor().clone(),
        header_payload.clone(),
        grpc_client::LineageIds::new(
            business_profile.merchant_id.clone(),
            business_profile.get_id().clone(),
        ),
        merchant_connector_account.clone(),
        payment_data.get_creds_identifier().map(|id| id.to_string()),
        execution_path,
        rollout_result,
    );

    update_gateway_system_in_feature_metadata(
        payment_data,
        match execution_path {
            ExecutionPath::UnifiedConnectorService => GatewaySystem::UnifiedConnectorService,
            ExecutionPath::ShadowUnifiedConnectorService | ExecutionPath::Direct => {
                GatewaySystem::Direct
            }
        },
    )?;

    // Update trackers before calling connector
    (_, *payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            &updated_state,
            req_state,
            platform.get_processor(),
            payment_data.clone(),
            None,
            header_payload.clone(),
            &dimensions.without_profile_id(),
        )
        .await?;

    let add_access_token_result = router_data
        .add_access_token(
            &updated_state,
            connector,
            platform.get_processor(),
            payment_data.get_creds_identifier(),
            &gateway_context,
        )
        .await?;
    let should_continue_further = access_token::update_router_data_with_access_token_result(
        &add_access_token_result,
        &mut router_data,
        &call_connector_action,
    );

    let router_data = match execution_path {
        ExecutionPath::UnifiedConnectorService => {
            if should_continue_further {
                router_data
                    .call_unified_connector_service_with_external_vault_proxy_v1(
                        &updated_state,
                        &header_payload,
                        gateway_context.lineage_ids.clone(),
                        &merchant_connector_account,
                        &external_vault_merchant_connector_account,
                        platform.get_processor(),
                        gateway_context.rollout_settings(),
                    )
                    .await?;
            }
            router_data
        }
        ExecutionPath::Direct | ExecutionPath::ShadowUnifiedConnectorService => {
            // Fallback: direct connector call via decide_flows
            let (connector_request, should_continue) = if should_continue_further {
                router_data
                    .build_flow_specific_connector_request(
                        &updated_state,
                        connector,
                        call_connector_action.clone(),
                    )
                    .await?
            } else {
                (None, false)
            };

            if should_continue {
                router_data.status = payment_data.get_payment_attempt().status;
                router_data
                    .decide_flows(
                        &updated_state,
                        connector,
                        call_connector_action,
                        connector_request,
                        business_profile,
                        header_payload.clone(),
                        return_raw_connector_response,
                        gateway_context,
                    )
                    .await?
            } else {
                router_data
            }
        }
    };

    Ok(router_data)
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn external_vault_proxy_for_payments_core<F, Res, Req, Op, FData, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    operation: Op,
    req: Req,
    auth_flow: services::AuthFlow,
    call_connector_action: CallConnectorAction,
    eligible_connectors: Option<Vec<enums::RoutableConnectors>>,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync + 'static,
    FData: Send + Sync + Clone,
    Op: Operation<F, Req, Data = D> + Send + Sync + Clone,
    Req: Debug + Authenticate + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    Res: transformers::ToResponse<F, D, Op>,
    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,
{
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
    let (payment_data, _req, connector_http_status_code, external_latency) =
        external_vault_proxy_for_payments_operation_core::<_, _, _, _, _>(
            &state,
            req_state,
            platform.clone(),
            profile_id,
            operation.clone(),
            req,
            call_connector_action,
            auth_flow,
            eligible_connectors,
            header_payload.clone(),
            return_raw_connector_response,
            dimensions,
        )
        .await?;

    Res::generate_response_with_callbacks(
        &state,
        payment_data,
        auth_flow,
        operation,
        connector_http_status_code,
        external_latency,
        header_payload.x_hs_latency,
        &platform,
    )
    .await
}

/// Whether the profile that ran the network token arm has clear-PAN retries enabled. An
/// unreadable profile counts as disabled.
#[cfg(feature = "v1")]
async fn is_clear_pan_retry_enabled_for_profile(
    state: &SessionState,
    platform: &domain::Platform,
    network_token_response: &payments_api::PaymentsResponse,
) -> bool {
    match network_token_response.profile_id.as_ref() {
        Some(profile_id) => state.accounts_store.find_business_profile_by_profile_id(
                    platform.get_processor().get_key_store(),
                    profile_id,
                )
            .await
            .map(|business_profile| business_profile.is_clear_pan_retries_enabled)
            .inspect_err(|error| {
                logger::error!(
                    ?error,
                    "could not read the profile to check is_clear_pan_retries_enabled; treating the vault card fallback as disabled"
                );
            })
            .unwrap_or(false),
        None => false,
    }
}

/// Whether a declined network-token arm may be re-run against the vault card. Mirrors the
/// clear-PAN rule in `retry.rs`: profile switch on, GSM decides `Retry` and sets
/// `clear_pan_possible`.
#[cfg(feature = "v1")]
async fn is_vault_card_fallback_eligible(
    state: &SessionState,
    platform: &domain::Platform,
    network_token_response: &payments_api::PaymentsResponse,
) -> bool {
    let issuer_details = network_token_response
        .error_details
        .as_ref()
        .and_then(|error_details| error_details.issuer_details.as_ref());
    // The response's `error_message` is `error_reason.or(error_message)`, while `retry.rs` keys
    // the GSM row on the raw connector message. Prefer the raw one so both look up the same row.
    let error_message = network_token_response
        .error_details
        .as_ref()
        .and_then(|error_details| error_details.connector_details.as_ref())
        .and_then(|connector_details| connector_details.message.clone())
        .or_else(|| network_token_response.error_message.clone());

    match (
        network_token_response.status,
        network_token_response.connector.clone(),
    ) {
        // The merchant-level switch gates this exactly as it gates the clear-PAN auto retry in
        // `retry.rs`, so a merchant that turned clear-PAN retries off does not get the fallback
        // either. Checked first, so a disabled profile costs no GSM lookup.
        (enums::IntentStatus::Failed, Some(connector)) => {
            // The vault card arm inherits arm one's gateway, and the external vault proxy has no
            // Direct implementation — a fallback that would land on Direct cannot authorize, so it
            // is not worth creating an attempt for.
            crate::core::unified_connector_service::is_ucs_execution_path_for_external_vault_proxy(
                state,
                platform.get_processor(),
                &connector,
                network_token_response
                    .payment_method
                    .unwrap_or(common_enums::PaymentMethod::Card),
                network_token_response.payment_method_type,
            )
            .await
            .unwrap_or(false)
                && is_clear_pan_retry_enabled_for_profile(state, platform, network_token_response)
                    .await
                && helpers::get_gsm_record(
                    state,
                    connector.clone(),
                    consts::PAYMENT_FLOW_STR,
                    &core_utils::get_flow_name::<api::Authorize>().unwrap_or_default(),
                    network_token_response.error_code.clone(),
                    error_message,
                    issuer_details.and_then(|details| details.code.clone()),
                    issuer_details
                        .and_then(|details| details.network_details.as_ref())
                        .and_then(|network_details| network_details.name.clone()),
                )
                .await
                .and_then(|gsm| gsm.feature_data.get_retry_feature_data())
                .map(|retry_feature_data| {
                    // Auto retries require the decision as well as the flag, so a row that permits a
                    // clear-PAN retry but decides `DoDefault` must not trigger the fallback either.
                    retry_feature_data.get_decision() == common_enums::GsmDecision::Retry
                        && retry_feature_data.is_clear_pan_possible()
                })
                .unwrap_or(false)
        }
        _ => false,
    }
}

/// Recovers the payment response carried by an [`ApplicationResponse`], if it carries one.
#[cfg(feature = "v1")]
fn payment_response_from_application_response(
    application_response: &services::ApplicationResponse<payments_api::PaymentsResponse>,
) -> Option<&payments_api::PaymentsResponse> {
    match application_response {
        services::ApplicationResponse::Json(response) => Some(response),
        services::ApplicationResponse::JsonWithHeaders((response, _)) => Some(response),
        _ => None,
    }
}

/// Runs a network-token MIT and, on a clear-PAN eligible decline, re-runs it against the vault
/// card under the same network transaction ID.
///
/// The arms run on different cores (`PaymentData<Authorize>` vs `PaymentData<ExternalVaultProxy>`),
/// so they are composed at the response level. The fallback runs at most once.
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn network_token_with_vault_card_fallback_core<Op>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile_id: Option<id_type::ProfileId>,
    operation: Op,
    req: payments_api::PaymentsRequest,
    fallback: Box<api_models::mandates::NetworkTokenWithVaultCardFallback>,
    auth_flow: services::AuthFlow,
    header_payload: HeaderPayload,
) -> RouterResponse<payments_api::PaymentsResponse>
where
    Op: Debug
        + Sync
        + Clone
        + Operation<api::Authorize, payments_api::PaymentsRequest, Data = PaymentData<api::Authorize>>,
{
    let all_keys_required = req.all_keys_required;

    let network_token_request = payments_api::PaymentsRequest {
        recurring_details: Some(fallback.to_network_token_arm()),
        ..req.clone()
    };

    let network_token_outcome = Box::pin(proxy_for_payments_core::<
        api::Authorize,
        payments_api::PaymentsResponse,
        _,
        _,
        _,
        PaymentData<api::Authorize>,
    >(
        state.clone(),
        req_state.clone(),
        platform.clone(),
        profile_id.clone(),
        operation,
        network_token_request,
        auth_flow,
        CallConnectorAction::Trigger,
        header_payload.clone(),
        req.all_keys_required,
    ))
    .await?;

    let network_token_response = payment_response_from_application_response(&network_token_outcome);

    let fallback_target = match network_token_response {
        Some(response) => {
            match is_vault_card_fallback_eligible(&state, &platform, response).await {
                true => Some((
                    response.payment_id.clone(),
                    response.payment_method,
                    response.payment_method_type,
                )),
                false => None,
            }
        }
        None => None,
    };

    match fallback_target {
        None => Ok(network_token_outcome),
        Some((payment_id, payment_method, payment_method_type)) => {
            logger::info!(
                payment_id = ?payment_id,
                "network token arm declined as clear-pan eligible, falling back to the vault card arm"
            );

            let vault_card_request = payments_api::PaymentsRequest {
                payment_id: Some(payments_api::PaymentIdType::PaymentIntentId(payment_id)),
                recurring_details: Some(fallback.to_vault_card_arm()),
                // A confirm call may omit these, having supplied them at create. Arm two creates a
                // fresh attempt, which needs them, so carry arm one's resolved values forward
                // rather than relying on the request repeating them.
                payment_method: payment_method.or(req.payment_method),
                payment_method_type: payment_method_type.or(req.payment_method_type),
                ..req
            };

            // No attempt bookkeeping here: the external vault proxy confirm operation always
            // advances the attempt count, so the vault card arm lands on its own attempt and arm
            // one's decline survives.
            Box::pin(external_vault_proxy_for_payments_core::<
                api::ExternalVaultProxy,
                payments_api::PaymentsResponse,
                _,
                _,
                _,
                PaymentData<api::ExternalVaultProxy>,
            >(
                state.clone(),
                req_state,
                platform.clone(),
                profile_id,
                // Always the confirm operation, for both endpoints: arm one has already persisted
                // the intent, including on a single-call create+confirm.
                PaymentExternalVaultProxyConfirm,
                vault_card_request,
                auth_flow,
                CallConnectorAction::Trigger,
                None,
                header_payload,
                all_keys_required,
            ))
            .await
        }
    }
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn proxy_for_payments_core<F, Res, Req, Op, FData, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync,
    Res: Clone + Into<api_models::payments::PaymentsResponse>,
    Req: Send + Sync + Authenticate,
    FData: Send + Sync + Clone,
    Op: Operation<F, Req, Data = D> + ValidateStatusForOperation + Send + Sync + Clone,
    Req: Debug,
    D: OperationSessionGetters<F>
        + OperationSessionSetters<F>
        + transformers::GenerateResponse<Res>
        + Send
        + Sync
        + Clone,
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    PaymentResponse: Operation<F, FData, Data = D>,

    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,
{
    operation
        .to_validate_request()?
        .validate_request(&req, &platform)?;

    let get_tracker_response = operation
        .to_get_tracker()?
        .get_trackers(
            &state,
            &payment_id,
            &req,
            &platform,
            &profile,
            &header_payload,
        )
        .await?;

    let (payment_data, _req, connector_http_status_code, external_latency) =
        proxy_for_payments_operation_core::<_, _, _, _, _>(
            &state,
            req_state,
            platform.clone(),
            profile.clone(),
            operation.clone(),
            req,
            get_tracker_response,
            call_connector_action,
            header_payload.clone(),
            return_raw_connector_response,
        )
        .await?;

    let cloned_payment_data = payment_data.clone();
    let payments_response = payment_data.generate_response(
        &state,
        connector_http_status_code,
        external_latency,
        header_payload.x_hs_latency,
        &platform,
        &profile,
        None,
    )?;

    utils::trigger_payments_webhook(
        &platform,
        profile,
        cloned_payment_data,
        &payments_response,
        &state,
    )
    .await
    .map_err(|error| logger::warn!(payments_outgoing_webhook_error = ?error))
    .ok();

    Ok(payments_response)
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn external_vault_proxy_for_payments_core<F, Res, Req, Op, FData, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync,
    Req: Send + Sync + Authenticate,
    FData: Send + Sync + Clone,
    Op: Operation<F, Req, Data = D> + ValidateStatusForOperation + Send + Sync + Clone,
    Req: Debug,
    D: OperationSessionGetters<F>
        + OperationSessionSetters<F>
        + transformers::GenerateResponse<Res>
        + Send
        + Sync
        + Clone,
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    PaymentResponse: Operation<F, FData, Data = D>,

    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,
{
    operation
        .to_validate_request()?
        .validate_request(&req, &platform)?;

    let get_tracker_response = operation
        .to_get_tracker()?
        .get_trackers(
            &state,
            &payment_id,
            &req,
            &platform,
            &profile,
            &header_payload,
        )
        .await?;

    let (payment_data, _req, connector_http_status_code, external_latency) =
        external_vault_proxy_for_payments_operation_core::<_, _, _, _, _>(
            &state,
            req_state,
            platform.clone(),
            profile.clone(),
            operation.clone(),
            req,
            get_tracker_response,
            call_connector_action,
            header_payload.clone(),
            return_raw_connector_response,
        )
        .await?;

    payment_data.generate_response(
        &state,
        connector_http_status_code,
        external_latency,
        header_payload.x_hs_latency,
        &platform,
        &profile,
        None,
    )
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn record_attempt_core(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    req: api_models::payments::PaymentsAttemptRecordRequest,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResponse<api_models::payments::PaymentAttemptRecordResponse> {
    Box::pin(record_attempt_and_get_intent(
        state,
        req_state,
        platform,
        profile,
        req,
        payment_id,
        header_payload,
    ))
    .await
    .map(|(response, _)| response)
}

/// Records an attempt like [`record_attempt_core`], and also returns the payment intent as the
/// record left it, so that a caller who goes on to work with the intent need not read it again.
#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn record_attempt_and_get_intent(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    req: api_models::payments::PaymentsAttemptRecordRequest,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResult<(
    services::ApplicationResponse<api_models::payments::PaymentAttemptRecordResponse>,
    domain_payments::PaymentIntent,
)> {
    tracing::Span::current().record(
        "merchant_id",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
    );

    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let operation: &operations::payment_attempt_record::PaymentAttemptRecord =
        &operations::payment_attempt_record::PaymentAttemptRecord;
    let boxed_operation: BoxedOperation<
        '_,
        api::RecordAttempt,
        api_models::payments::PaymentsAttemptRecordRequest,
        domain_payments::PaymentAttemptRecordData<api::RecordAttempt>,
    > = Box::new(operation);

    let _validate_result = boxed_operation
        .to_validate_request()?
        .validate_request(&req, &platform)?;

    tracing::Span::current().record("global_payment_id", payment_id.get_string_repr());

    let operations::GetTrackerResponse { payment_data } = boxed_operation
        .to_get_tracker()?
        .get_trackers(
            &state,
            &payment_id,
            &req,
            &platform,
            &profile,
            &header_payload,
        )
        .await?;
    let default_payment_status_data = PaymentStatusData {
        flow: PhantomData,
        payment_intent: payment_data.payment_intent.clone(),
        payment_attempt: payment_data.payment_attempt.clone(),
        attempts: None,
        should_sync_with_connector: false,
        payment_address: payment_data.payment_address.clone(),
        merchant_connector_details: None,
    };

    // A transaction recorded without connector accounts has no connector to be synced with.
    let should_skip_connector_sync = req.triggered_by == common_enums::TriggeredBy::Internal
        || !req.connector_details.has_connector_accounts();

    let payment_status_data = should_skip_connector_sync
    .then(|| default_payment_status_data.clone())
    .async_unwrap_or_else(|| async {
        match Box::pin(proxy_for_payments_operation_core::<
            api::PSync,
            _,
            _,
            _,
            PaymentStatusData<api::PSync>,
        >(
            &state,
            req_state.clone(),
            platform.clone(),
            profile.clone(),
            operations::PaymentGet,
            api::PaymentsRetrieveRequest {
                force_sync: true,
                expand_attempts: false,
                param: None,
                return_raw_connector_response: None,
                merchant_connector_details: None,
            },
            operations::GetTrackerResponse {
                payment_data: PaymentStatusData {
                    flow: PhantomData,
                    payment_intent: payment_data.payment_intent.clone(),
                    payment_attempt: payment_data.payment_attempt.clone(),
                    attempts: None,
                    should_sync_with_connector: true,
                    payment_address: payment_data.payment_address.clone(),
                    merchant_connector_details: None,
                },
            },
            CallConnectorAction::Trigger,
            HeaderPayload::default(),
            None,))
        .await
        {
            Ok((data, _, _, _)) => data,
            Err(err) => {
                router_env::logger::error!(error=?err, "proxy_for_payments_operation_core failed for external payment attempt");
                default_payment_status_data
            }
        }
    })
    .await;

    let record_payment_data = domain_payments::PaymentAttemptRecordData {
        flow: PhantomData,
        payment_intent: payment_status_data.payment_intent,
        payment_attempt: payment_status_data.payment_attempt,
        revenue_recovery_data: payment_data.revenue_recovery_data.clone(),
        payment_address: payment_data.payment_address.clone(),
    };

    let (_operation, final_payment_data) = boxed_operation
        .to_update_tracker()?
        .update_trackers(
            &state,
            req_state,
            platform.get_processor(),
            record_payment_data,
            None,
            header_payload.clone(),
            &dimensions,
        )
        .await?;

    let payment_intent = final_payment_data.payment_intent.clone();
    let response = transformers::GenerateResponse::generate_response(
        final_payment_data,
        &state,
        None,
        None,
        header_payload.x_hs_latency,
        &platform,
        &profile,
        None,
    )?;
    Ok((response, payment_intent))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn payments_intent_core<F, Res, Req, Op, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync,
    Op: Operation<F, Req, Data = D> + Send + Sync + Clone,
    Req: Debug + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    Res: transformers::ToResponse<F, D, Op>,
{
    let (payment_data, _req, customer) = payments_intent_operation_core::<_, _, _, _>(
        &state,
        req_state,
        platform.clone(),
        profile,
        operation.clone(),
        req,
        payment_id,
        header_payload.clone(),
    )
    .await?;

    Res::generate_response_with_callbacks(
        &state,
        payment_data,
        customer,
        operation,
        None,
        None,
        header_payload.x_hs_latency,
        &platform,
    )
    .await
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn payments_list_attempts_using_payment_intent_id<F, Res, Req, Op, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync,
    Op: Operation<F, Req, Data = D> + Send + Sync + Clone,
    Req: Debug + Clone,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
    Res: transformers::ToResponse<F, D, Op>,
{
    let (payment_data, _req, customer) = payments_attempt_operation_core::<_, _, _, _>(
        &state,
        req_state,
        platform.clone(),
        profile,
        operation.clone(),
        req,
        payment_id,
        header_payload.clone(),
    )
    .await?;

    Res::generate_response_with_callbacks(
        &state,
        payment_data,
        customer,
        operation,
        None,
        None,
        header_payload.x_hs_latency,
        &platform,
    )
    .await
}

#[cfg(all(feature = "v2", feature = "olap"))]
#[allow(clippy::too_many_arguments)]
pub async fn revenue_recovery_get_intent_core(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    request: api_models::payments::PaymentsGetIntentRequest,
    global_payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResponse<RevenueRecoveryGetIntentResponse> {
    use hyperswitch_domain_models::payments::PaymentIntentData;

    use crate::core::revenue_recovery::{get_workflow_entries, map_recovery_status, tokens};

    // Get payment intent using the existing operation
    let (payment_data, _req, customer) = Box::pin(payments_intent_operation_core::<
        api::PaymentGetIntent,
        _,
        _,
        PaymentIntentData<api::PaymentGetIntent>,
    >(
        &state,
        req_state,
        platform.clone(),
        profile.clone(),
        operations::PaymentGetIntent,
        request.clone(),
        global_payment_id.clone(),
        header_payload.clone(),
    ))
    .await?;

    let payment_intent = payment_data.get_payment_intent();

    // The intent is fetched by id alone, so make sure it belongs to the caller
    if !utils::is_owned_by_merchant_and_profile(
        &platform,
        &profile,
        &payment_intent.merchant_id,
        &payment_intent.profile_id,
    ) {
        return Err(errors::ApiErrorResponse::PaymentNotFound.into());
    }

    // Get workflow entries to determine recovery status
    let (calculate_workflow, execute_workflow) = get_workflow_entries(&state, &payment_intent.id)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to fetch workflow entries")?;

    // Get billing connector account to get retry threshold
    let billing_mca_id = payment_intent.get_billing_merchant_connector_account_id();
    let max_retry_threshold = if let Some(billing_mca_id) = billing_mca_id {
        state
            .accounts_store
            .find_merchant_connector_account_by_id(
                &billing_mca_id,
                platform.get_processor().get_key_store(),
            )
            .await
            .ok()
            .and_then(|mca| mca.get_retry_threshold())
            .unwrap_or(0)
    } else {
        0
    };

    // Map recovery status
    let recovery_status = map_recovery_status(
        payment_intent.status,
        calculate_workflow.as_ref(),
        execute_workflow.as_ref(),
        payment_intent.attempt_count,
        max_retry_threshold.try_into().unwrap_or(0),
        payment_intent.get_external_trigger_next_retry(),
    );

    // Get card_attached count from Redis
    let card_attached = if let Some(connector_customer_id) =
        payment_intent.get_connector_customer_id_from_feature_metadata()
    {
        let token_owner = tokens::TokenOwner {
            merchant_id: &payment_intent.merchant_id,
            connector_customer_id: &connector_customer_id,
        };
        tokens::load(&state, &token_owner)
            .await
            .ok()
            .and_then(|customer_tokens| customer_tokens.count().try_into().ok())
            .unwrap_or(0)
    } else {
        0
    };

    let response = transformers::generate_revenue_recovery_get_intent_response(
        payment_data,
        recovery_status,
        card_attached,
    );

    Ok(services::ApplicationResponse::Json(response))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn payments_get_intent_using_merchant_reference(
    state: SessionState,
    platform: domain::Platform,
    profile: domain::Profile,
    req_state: ReqState,
    merchant_reference_id: &id_type::PaymentReferenceId,
    header_payload: HeaderPayload,
) -> RouterResponse<api::PaymentsIntentResponse> {
    let db = state.store.as_ref();
    let storage_scheme = platform.get_processor().get_storage_scheme();
    let payment_intent = db
        .find_payment_intent_by_merchant_reference_id_profile_id(
            merchant_reference_id,
            profile.get_id(),
            platform.get_processor().get_key_store(),
            &storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

    let (payment_data, _req, customer) = Box::pin(payments_intent_operation_core::<
        api::PaymentGetIntent,
        _,
        _,
        PaymentIntentData<api::PaymentGetIntent>,
    >(
        &state,
        req_state,
        platform.clone(),
        profile.clone(),
        operations::PaymentGetIntent,
        api_models::payments::PaymentsGetIntentRequest {
            id: payment_intent.get_id().clone(),
        },
        payment_intent.get_id().clone(),
        header_payload.clone(),
    ))
    .await?;

    <api::PaymentsIntentResponse as transformers::ToResponse<
        api::PaymentGetIntent,
        PaymentIntentData<api::PaymentGetIntent>,
        operations::PaymentGetIntent,
    >>::generate_response_with_callbacks(
        &state,
        payment_data,
        customer,
        operations::PaymentGetIntent,
        None,
        None,
        header_payload.x_hs_latency,
        &platform,
    )
    .await
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn payments_core<F, Res, Req, Op, FData, D>(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    operation: Op,
    req: Req,
    payment_id: id_type::GlobalPaymentId,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
) -> RouterResponse<Res>
where
    F: Send + Clone + Sync,
    Req: Send + Sync + Authenticate,
    FData: Send + Sync + Clone + serde::Serialize,
    Op: Operation<F, Req, Data = D> + ValidateStatusForOperation + Send + Sync + Clone,
    Req: Debug,
    D: OperationSessionGetters<F>
        + OperationSessionSetters<F>
        + transformers::GenerateResponse<Res>
        + Send
        + Sync
        + Clone,
    // To create connector flow specific interface data
    D: ConstructFlowSpecificData<F, FData, router_types::PaymentsResponseData>,
    RouterData<F, FData, router_types::PaymentsResponseData>: Feature<F, FData>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, FData, router_types::PaymentsResponseData>,

    // To perform router related operation for PaymentResponse
    PaymentResponse: Operation<F, FData, Data = D>,

    // To create updatable objects in post update tracker
    RouterData<F, FData, router_types::PaymentsResponseData>:
        hyperswitch_domain_models::router_data::TrackerPostUpdateObjects<F, FData, D>,
{
    // Validate the request fields
    operation
        .to_validate_request()?
        .validate_request(&req, &platform)?;

    // Get the tracker related information. This includes payment intent and payment attempt
    let get_tracker_response = operation
        .to_get_tracker()?
        .get_trackers(
            &state,
            &payment_id,
            &req,
            &platform,
            &profile,
            &header_payload,
        )
        .await?;

    let (payment_data, connector_http_status_code, external_latency, connector_response_data) =
        if state.conf.merchant_id_auth.merchant_id_auth_enabled {
            let (
                payment_data,
                _req,
                connector_http_status_code,
                external_latency,
                connector_response_data,
            ) = internal_payments_operation_core::<_, _, _, _, _>(
                &state,
                req_state,
                platform.clone(),
                &profile,
                operation.clone(),
                req,
                get_tracker_response,
                call_connector_action,
                header_payload.clone(),
            )
            .await?;
            (
                payment_data,
                connector_http_status_code,
                external_latency,
                connector_response_data,
            )
        } else {
            let (
                payment_data,
                _req,
                _customer,
                connector_http_status_code,
                external_latency,
                connector_response_data,
            ) = payments_operation_core::<_, _, _, _, _>(
                &state,
                req_state,
                platform.clone(),
                &profile,
                operation.clone(),
                req,
                get_tracker_response,
                call_connector_action,
                header_payload.clone(),
            )
            .await?;
            (
                payment_data,
                connector_http_status_code,
                external_latency,
                connector_response_data,
            )
        };

    payment_data.generate_response(
        &state,
        connector_http_status_code,
        external_latency,
        header_payload.x_hs_latency,
        &platform,
        &profile,
        Some(connector_response_data),
    )
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "v2")]
pub(crate) async fn payments_execute_wrapper(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    request: payments_api::PaymentsConfirmIntentRequest,
    header_payload: HeaderPayload,
    payment_id: id_type::GlobalPaymentId,
) -> RouterResponse<payments_api::PaymentsResponse> {
    if request.split_payment_method_data.is_none() {
        Box::pin(payments_core::<
            api::Authorize,
            api_models::payments::PaymentsResponse,
            _,
            _,
            _,
            PaymentConfirmData<api::Authorize>,
        >(
            state,
            req_state,
            platform,
            profile,
            operations::PaymentIntentConfirm,
            request,
            payment_id,
            CallConnectorAction::Trigger,
            header_payload,
        ))
        .await
    } else {
        Box::pin(super::split_payments::split_payments_execute_core(
            state,
            req_state,
            platform,
            profile,
            request,
            header_payload,
            payment_id,
        ))
        .await
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "v2")]
pub(crate) async fn payments_create_and_confirm_intent(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    request: payments_api::PaymentsRequest,
    header_payload: HeaderPayload,
) -> RouterResponse<payments_api::PaymentsResponse> {
    use hyperswitch_domain_models::{
        payments::PaymentIntentData, router_flow_types::PaymentCreateIntent,
    };

    let payment_id = id_type::GlobalPaymentId::generate(&state.conf.cell_information.id);

    let payload = payments_api::PaymentsCreateIntentRequest::from(&request);

    let create_intent_response = Box::pin(payments_intent_core::<
        PaymentCreateIntent,
        payments_api::PaymentsIntentResponse,
        _,
        _,
        PaymentIntentData<PaymentCreateIntent>,
    >(
        state.clone(),
        req_state.clone(),
        platform.clone(),
        profile.clone(),
        operations::PaymentIntentCreate,
        payload,
        payment_id.clone(),
        header_payload.clone(),
    ))
    .await?;

    logger::info!(?create_intent_response);

    let create_intent_response = create_intent_response
        .get_json_body()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unexpected response from payments core")?;

    let payload = payments_api::PaymentsConfirmIntentRequest::from(&request);

    let confirm_intent_response = decide_authorize_or_setup_intent_flow(
        state,
        req_state,
        platform,
        profile,
        &create_intent_response,
        payload,
        payment_id,
        header_payload,
    )
    .await?;

    logger::info!(?confirm_intent_response);

    Ok(confirm_intent_response)
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
async fn decide_authorize_or_setup_intent_flow(
    state: SessionState,
    req_state: ReqState,
    platform: domain::Platform,
    profile: domain::Profile,
    create_intent_response: &payments_api::PaymentsIntentResponse,
    confirm_intent_request: payments_api::PaymentsConfirmIntentRequest,
    payment_id: id_type::GlobalPaymentId,
    header_payload: HeaderPayload,
) -> RouterResponse<payments_api::PaymentsResponse> {
    use hyperswitch_domain_models::{
        payments::PaymentConfirmData,
        router_flow_types::{Authorize, SetupMandate},
    };

    if create_intent_response.amount_details.order_amount == MinorUnit::zero() {
        Box::pin(payments_core::<
            SetupMandate,
            api_models::payments::PaymentsResponse,
            _,
            _,
            _,
            PaymentConfirmData<SetupMandate>,
        >(
            state,
            req_state,
            platform,
            profile,
            operations::PaymentIntentConfirm,
            confirm_intent_request,
            payment_id,
            CallConnectorAction::Trigger,
            header_payload,
        ))
        .await
    } else {
        Box::pin(payments_core::<
            Authorize,
            api_models::payments::PaymentsResponse,
            _,
            _,
            _,
            PaymentConfirmData<Authorize>,
        >(
            state,
            req_state,
            platform,
            profile,
            operations::PaymentIntentConfirm,
            confirm_intent_request,
            payment_id,
            CallConnectorAction::Trigger,
            header_payload,
        ))
        .await
    }
}

fn is_start_pay<Op: Debug>(operation: &Op) -> bool {
    format!("{operation:?}").eq("PaymentStart")
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct PaymentsRedirectResponseData {
    pub connector: Option<String>,
    pub param: Option<String>,
    pub merchant_id: Option<id_type::MerchantId>,
    pub json_payload: Option<serde_json::Value>,
    pub resource_id: api::PaymentIdType,
    pub force_sync: bool,
    pub creds_identifier: Option<String>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct PaymentsRedirectResponseData {
    pub payment_id: id_type::GlobalPaymentId,
    pub query_params: String,
    pub json_payload: Option<serde_json::Value>,
}

#[async_trait::async_trait]
pub trait PaymentRedirectFlow: Sync {
    // Associated type for call_payment_flow response
    type PaymentFlowResponse;

    #[cfg(feature = "v1")]
    #[allow(clippy::too_many_arguments)]
    async fn call_payment_flow(
        &self,
        state: &SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        req: PaymentsRedirectResponseData,
        connector_action: CallConnectorAction,
        connector: String,
        payment_id: id_type::PaymentId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
    ) -> RouterResult<Self::PaymentFlowResponse>;

    #[cfg(feature = "v2")]
    #[allow(clippy::too_many_arguments)]
    async fn call_payment_flow(
        &self,
        state: &SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        profile: domain::Profile,
        req: PaymentsRedirectResponseData,
    ) -> RouterResult<Self::PaymentFlowResponse>;

    fn get_payment_action(&self) -> services::PaymentAction;

    #[cfg(feature = "v1")]
    fn generate_response(
        &self,
        payment_flow_response: &Self::PaymentFlowResponse,
        payment_id: id_type::PaymentId,
        connector: String,
        state: &SessionState,
    ) -> RouterResult<services::ApplicationResponse<api::RedirectionResponse>>;

    #[cfg(feature = "v2")]
    fn generate_response(
        &self,
        payment_flow_response: &Self::PaymentFlowResponse,
    ) -> RouterResult<services::ApplicationResponse<api::RedirectionResponse>>;

    #[cfg(feature = "v1")]
    async fn handle_payments_redirect_response(
        &self,
        state: SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        req: PaymentsRedirectResponseData,
    ) -> RouterResponse<api::RedirectionResponse> {
        metrics::REDIRECTION_TRIGGERED.add(
            1,
            router_env::metric_attributes!(
                (
                    "connector",
                    req.connector.to_owned().unwrap_or("null".to_string()),
                ),
                (
                    "merchant_id",
                    platform.get_processor().get_account().get_id().clone()
                ),
            ),
        );
        let connector = req.connector.clone().get_required_value("connector")?;

        let query_params = req.param.clone().get_required_value("param")?;

        #[cfg(feature = "v1")]
        let resource_id = api::PaymentIdTypeExt::get_payment_intent_id(&req.resource_id)
            .change_context(errors::ApiErrorResponse::MissingRequiredField {
                field_name: "payment_id".into(),
            })?;

        let (payment_intent, payment_attempt) =
            operations::payment_status::get_payment_intent_payment_attempt(
                &state,
                &req.resource_id,
                &platform.get_processor().get_processor_merchant_id(),
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
                None,
            )
            .await?;
        // All redirect URLs name the payment connector, including the external
        // authentication return URL. Verify it against the active attempt.
        if payment_attempt.connector.as_deref() != Some(connector.as_str()) {
            return Err(errors::ApiErrorResponse::PreconditionFailed {
                message: "The connector in the redirect URL does not match the active payment attempt"
                    .to_string(),
            })
            .attach_printable(format!(
                "Redirect connector {connector} does not match active payment attempt connector {:?}",
                payment_attempt.connector
            ));
        }
        let payment_pre_fetched_info = Some(operations::PaymentPreFetchedInformation {
            payment_intent,
            payment_attempt,
        });

        #[cfg(feature = "v2")]
        //TODO: Will get the global payment id from the resource id, we need to handle this in the further flow
        let resource_id: id_type::PaymentId = todo!();

        // This connector data is ephemeral, the call payment flow will get new connector data
        // with merchant account details, so the connector_id can be safely set to None here
        let connector_data = api::ConnectorData::get_connector_by_name(
            &state.conf.connectors,
            &connector,
            api::GetToken::Connector,
            None,
        )?;

        let flow_type = connector_data
            .connector
            .get_flow_type(
                &query_params,
                req.json_payload.clone(),
                self.get_payment_action(),
            )
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to decide the response flow")?;

        let payment_flow_response = self
            .call_payment_flow(
                &state,
                req_state,
                platform,
                req.clone(),
                flow_type,
                connector.clone(),
                resource_id.clone(),
                payment_pre_fetched_info,
            )
            .await?;

        self.generate_response(&payment_flow_response, resource_id, connector, &state)
    }

    #[cfg(feature = "v2")]
    #[allow(clippy::too_many_arguments)]
    async fn handle_payments_redirect_response(
        &self,
        state: SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        profile: domain::Profile,
        request: PaymentsRedirectResponseData,
    ) -> RouterResponse<api::RedirectionResponse> {
        metrics::REDIRECTION_TRIGGERED.add(
            1,
            router_env::metric_attributes!((
                "merchant_id",
                platform.get_processor().get_account().get_id().clone()
            )),
        );

        let payment_flow_response = self
            .call_payment_flow(&state, req_state, platform, profile, request)
            .await?;

        self.generate_response(&payment_flow_response)
    }
}

#[derive(Clone, Debug)]
pub struct PaymentRedirectCompleteAuthorize;

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl PaymentRedirectFlow for PaymentRedirectCompleteAuthorize {
    type PaymentFlowResponse = router_types::RedirectPaymentFlowResponse;

    #[allow(clippy::too_many_arguments)]
    async fn call_payment_flow(
        &self,
        state: &SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        req: PaymentsRedirectResponseData,
        connector_action: CallConnectorAction,
        _connector: String,
        _payment_id: id_type::PaymentId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
    ) -> RouterResult<Self::PaymentFlowResponse> {
        let payment_confirm_req = api::PaymentsRequest {
            payment_id: Some(req.resource_id.clone()),
            merchant_id: req.merchant_id.clone(),
            merchant_connector_details: req.creds_identifier.map(|creds_id| {
                api::MerchantConnectorDetailsWrap {
                    creds_identifier: creds_id,
                    encoded_data: None,
                }
            }),
            feature_metadata: Some(api_models::payments::FeatureMetadata {
                // Complete authorize merges the redirect response with stored payment metadata.
                multi_currency_processing: None,
                redirect_response: Some(api_models::payments::RedirectResponse {
                    param: req.param.map(Secret::new),
                    json_payload: Some(req.json_payload.unwrap_or(serde_json::json!({})).into()),
                }),
                search_tags: None,
                apple_pay_recurring_details: None,
                pix_additional_details: None,
                boleto_additional_details: None,
                pix_automatico_additional_details: None,
                finix_additional_details: None,
                skip_call_to_cau: None,
            }),
            ..Default::default()
        };
        let response = Box::pin(payments_core::<
            api::CompleteAuthorize,
            api::PaymentsResponse,
            _,
            _,
            _,
            _,
        >(
            state.clone(),
            req_state,
            platform.clone(),
            None,
            operations::payment_complete_authorize::CompleteAuthorize,
            payment_confirm_req,
            services::api::AuthFlow::Merchant,
            connector_action,
            None,
            None,
            HeaderPayload::default(),
            payment_pre_fetched_info,
        ))
        .await?;
        let payments_response = match response {
            services::ApplicationResponse::Json(response) => Ok(response),
            services::ApplicationResponse::JsonWithHeaders((response, _)) => Ok(response),
            _ => Err(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to get the response in json"),
        }?;
        let profile_id = payments_response
            .profile_id
            .as_ref()
            .get_required_value("profile_id")?;
        let business_profile = state
            .accounts_store
            .find_business_profile_by_profile_id(
                platform.get_processor().get_key_store(),
                profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })?;
        Ok(router_types::RedirectPaymentFlowResponse {
            payments_response,
            business_profile,
        })
    }

    fn get_payment_action(&self) -> services::PaymentAction {
        services::PaymentAction::CompleteAuthorize
    }

    fn generate_response(
        &self,
        payment_flow_response: &Self::PaymentFlowResponse,
        payment_id: id_type::PaymentId,
        connector: String,
        state: &SessionState,
    ) -> RouterResult<services::ApplicationResponse<api::RedirectionResponse>> {
        let payments_response = &payment_flow_response.payments_response;
        // There might be multiple redirections needed for some flows
        // If the status is requires customer action, then send the startpay url again
        // The redirection data must have been provided and updated by the connector
        let redirection_response = match payments_response.status {
            enums::IntentStatus::RequiresCustomerAction => {
                let startpay_url = payments_response
                    .next_action
                    .clone()
                    .and_then(|next_action_data| match next_action_data {
                        api_models::payments::NextActionData::RedirectToUrl { redirect_to_url } => Some(redirect_to_url),
                        api_models::payments::NextActionData::RedirectInsidePopup{popup_url, ..} => Some(popup_url),
                        api_models::payments::NextActionData::DisplayBankTransferInformation { .. } => None,
                        api_models::payments::NextActionData::ThirdPartySdkSessionToken { .. } => None,
                        api_models::payments::NextActionData::QrCodeInformation{..} => None,
                        api_models::payments::NextActionData::FetchQrCodeInformation{..} => None,
                        api_models::payments::NextActionData::DisplayVoucherInformation{ .. } => None,
                        api_models::payments::NextActionData::WaitScreenInformation{..} => None,
                        api_models::payments::NextActionData::ThreeDsInvoke{..} => None,
                        api_models::payments::NextActionData::InvokeSdkClient{..} => None,
                        api_models::payments::NextActionData::CollectOtp{ .. } => None,
                        api_models::payments::NextActionData::InvokeHiddenIframe{ .. } => None,
                        api_models::payments::NextActionData::InvokeUpiIntentSdk{ .. } => None,
                        api_models::payments::NextActionData::InvokeUpiQrFlow{ .. } => None,
                        api_models::payments::NextActionData::InvokeDdc { .. } => None,
                    })
                    .ok_or(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "did not receive redirect to url when status is requires customer action",
                    )?;
                Ok(api::RedirectionResponse {
                    return_url: String::new(),
                    params: vec![],
                    return_url_with_query_params: startpay_url,
                    http_method: "GET".to_string(),
                    headers: vec![],
                })
            }
            // If the status is terminal status, then redirect to merchant return url to provide status
            enums::IntentStatus::Succeeded
            | enums::IntentStatus::Failed
            | enums::IntentStatus::Cancelled | enums::IntentStatus::RequiresCapture| enums::IntentStatus::Processing=> helpers::get_handle_response_url(
                payment_id,
                &payment_flow_response.business_profile,
                payments_response,
                connector.clone(),
            ),
            _ => Err(errors::ApiErrorResponse::InternalServerError).attach_printable_lazy(|| format!("Could not proceed with payment as payment status {} cannot be handled during redirection",payments_response.status))?
        }?;

        let connector_enum: enums::Connector = connector
            .parse()
            .map_err(|err| {
                logger::error!(
                    "Invalid connector name received. Parsing Failed with error : {:?}",
                    err
                );
                errors::ApiErrorResponse::InternalServerError
            })
            .attach_printable_lazy(|| format!("Invalid connector name received: {}", connector))?;

        if state
            .conf
            .notify_iframe_exit_and_redirect
            .connector_list
            .contains(&connector_enum)
        {
            let html = core_utils::get_html_redirect_response_after_ddc(
                redirection_response.return_url_with_query_params,
                "required", // hard-coded for now, need to update as we add support for other connectors
            )?;
            return Ok(services::ApplicationResponse::Form(Box::new(
                services::RedirectionFormData {
                    callback_url: None,
                    redirect_form: services::RedirectForm::Html { html_data: html },
                    payment_method_data: None,
                    amount: payments_response.amount.to_string(),
                    currency: payments_response.currency.clone(),
                },
            )));
        }

        if payments_response
            .is_iframe_redirection_enabled
            .unwrap_or(false)
        {
            // html script to check if inside iframe, then send post message to parent for redirection else redirect self to return_url
            let html = core_utils::get_html_redirect_response_popup(
                redirection_response.return_url_with_query_params,
            )?;
            Ok(services::ApplicationResponse::Form(Box::new(
                services::RedirectionFormData {
                    callback_url: None,
                    redirect_form: services::RedirectForm::Html { html_data: html },
                    payment_method_data: None,
                    amount: payments_response.amount.to_string(),
                    currency: payments_response.currency.clone(),
                },
            )))
        } else {
            Ok(services::ApplicationResponse::JsonForRedirection(
                redirection_response,
            ))
        }
    }
}

#[derive(Clone, Debug)]
pub struct PaymentRedirectSync;

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl PaymentRedirectFlow for PaymentRedirectSync {
    type PaymentFlowResponse = router_types::RedirectPaymentFlowResponse;

    #[allow(clippy::too_many_arguments)]
    async fn call_payment_flow(
        &self,
        state: &SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        req: PaymentsRedirectResponseData,
        connector_action: CallConnectorAction,
        _connector: String,
        _payment_id: id_type::PaymentId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
    ) -> RouterResult<Self::PaymentFlowResponse> {
        let payment_sync_req = api::PaymentsRetrieveRequest {
            resource_id: req.resource_id,
            merchant_id: req.merchant_id,
            param: req.param,
            force_sync: req.force_sync,
            connector: req.connector,
            merchant_connector_details: req.creds_identifier.map(|creds_id| {
                api::MerchantConnectorDetailsWrap {
                    creds_identifier: creds_id,
                    encoded_data: None,
                }
            }),
            client_secret: None,
            expand_attempts: None,
            expand_captures: None,
            all_keys_required: None,
        };
        let response = Box::pin(
            payments_core::<api::PSync, api::PaymentsResponse, _, _, _, _>(
                state.clone(),
                req_state,
                platform.clone(),
                None,
                PaymentStatus,
                payment_sync_req,
                services::api::AuthFlow::Merchant,
                connector_action,
                None,
                None,
                HeaderPayload::default(),
                payment_pre_fetched_info,
            ),
        )
        .await?;
        let payments_response = match response {
            services::ApplicationResponse::Json(response) => Ok(response),
            services::ApplicationResponse::JsonWithHeaders((response, _)) => Ok(response),
            _ => Err(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to get the response in json"),
        }?;
        let profile_id = payments_response
            .profile_id
            .as_ref()
            .get_required_value("profile_id")?;
        let business_profile = state
            .accounts_store
            .find_business_profile_by_profile_id(
                platform.get_processor().get_key_store(),
                profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })?;
        Ok(router_types::RedirectPaymentFlowResponse {
            payments_response,
            business_profile,
        })
    }
    fn generate_response(
        &self,
        payment_flow_response: &Self::PaymentFlowResponse,
        payment_id: id_type::PaymentId,
        connector: String,
        state: &SessionState,
    ) -> RouterResult<services::ApplicationResponse<api::RedirectionResponse>> {
        let payments_response = &payment_flow_response.payments_response;
        let redirect_response = helpers::get_handle_response_url(
            payment_id.clone(),
            &payment_flow_response.business_profile,
            payments_response,
            connector.clone(),
        )?;

        let connector_enum: enums::Connector = connector
            .parse()
            .map_err(|err| {
                logger::error!("Failed to parse connector: {:?}", err);
                errors::ApiErrorResponse::InternalServerError
            })
            .attach_printable_lazy(|| format!("Invalid connector name received: {}", connector))?;

        if state
            .conf
            .notify_iframe_exit_and_redirect
            .connector_list
            .contains(&connector_enum)
        {
            let html = core_utils::get_html_redirect_response_after_ddc(
                redirect_response.return_url_with_query_params,
                "required", // hard-coded for now, need to update as we add support for other connectors
            )?;
            return Ok(services::ApplicationResponse::Form(Box::new(
                services::RedirectionFormData {
                    callback_url: None,
                    redirect_form: services::RedirectForm::Html { html_data: html },
                    payment_method_data: None,
                    amount: payments_response.amount.to_string(),
                    currency: payments_response.currency.clone(),
                },
            )));
        }

        if payments_response
            .is_iframe_redirection_enabled
            .unwrap_or(false)
        {
            // html script to check if inside iframe, then send post message to parent for redirection else redirect self to return_url
            let html = core_utils::get_html_redirect_response_popup(
                redirect_response.return_url_with_query_params,
            )?;
            Ok(services::ApplicationResponse::Form(Box::new(
                services::RedirectionFormData {
                    callback_url: None,
                    redirect_form: services::RedirectForm::Html { html_data: html },
                    payment_method_data: None,
                    amount: payments_response.amount.to_string(),
                    currency: payments_response.currency.clone(),
                },
            )))
        } else {
            Ok(services::ApplicationResponse::JsonForRedirection(
                redirect_response,
            ))
        }
    }

    fn get_payment_action(&self) -> services::PaymentAction {
        services::PaymentAction::PSync
    }
}

#[cfg(feature = "v2")]
impl ValidateStatusForOperation for &PaymentRedirectSync {
    fn validate_status_for_operation(
        &self,
        intent_status: common_enums::IntentStatus,
    ) -> Result<(), errors::ApiErrorResponse> {
        match intent_status {
            common_enums::IntentStatus::RequiresCustomerAction => Ok(()),
            common_enums::IntentStatus::Succeeded
            | common_enums::IntentStatus::Conflicted
            | common_enums::IntentStatus::Failed
            | common_enums::IntentStatus::Cancelled
            | common_enums::IntentStatus::CancelledPostCapture
            | common_enums::IntentStatus::Processing
            | common_enums::IntentStatus::RequiresPaymentMethod
            | common_enums::IntentStatus::RequiresMerchantAction
            | common_enums::IntentStatus::RequiresCapture
            | common_enums::IntentStatus::PartiallyAuthorizedAndRequiresCapture
            | common_enums::IntentStatus::PartiallyCaptured
            | common_enums::IntentStatus::PartiallyCapturedAndProcessing
            | common_enums::IntentStatus::RequiresConfirmation
            | common_enums::IntentStatus::PartiallyCapturedAndCapturable
            | common_enums::IntentStatus::Expired
            | common_enums::IntentStatus::Review => {
                Err(errors::ApiErrorResponse::PaymentUnexpectedState {
                    current_flow: format!("{self:?}"),
                    field_name: "status".into(),
                    current_value: intent_status.to_string(),
                    states: ["requires_customer_action".to_string()].join(", "),
                })
            }
        }
    }
}

#[cfg(feature = "v2")]
#[async_trait::async_trait]
impl PaymentRedirectFlow for PaymentRedirectSync {
    type PaymentFlowResponse =
        router_types::RedirectPaymentFlowResponse<PaymentStatusData<api::PSync>>;

    async fn call_payment_flow(
        &self,
        state: &SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        profile: domain::Profile,
        req: PaymentsRedirectResponseData,
    ) -> RouterResult<Self::PaymentFlowResponse> {
        let payment_id = req.payment_id.clone();

        let payment_sync_request = api::PaymentsRetrieveRequest {
            param: Some(req.query_params.clone()),
            force_sync: true,
            expand_attempts: false,
            return_raw_connector_response: None,
            merchant_connector_details: None, // TODO: Implement for connectors requiring 3DS or redirection-based authentication flows.
        };

        let operation = operations::PaymentGet;
        let boxed_operation: BoxedOperation<
            '_,
            api::PSync,
            api::PaymentsRetrieveRequest,
            PaymentStatusData<api::PSync>,
        > = Box::new(operation);

        let get_tracker_response = boxed_operation
            .to_get_tracker()?
            .get_trackers(
                state,
                &payment_id,
                &payment_sync_request,
                &platform,
                &profile,
                &HeaderPayload::default(),
            )
            .await?;

        let payment_data = &get_tracker_response.payment_data;
        self.validate_status_for_operation(payment_data.payment_intent.status)?;

        let payment_attempt = payment_data.payment_attempt.clone();

        let connector = payment_attempt
            .connector
            .as_ref()
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "connector is not set in payment attempt in finish redirection flow",
            )?;

        // This connector data is ephemeral, the call payment flow will get new connector data
        // with merchant account details, so the connector_id can be safely set to None here
        let connector_data = api::ConnectorData::get_connector_by_name(
            &state.conf.connectors,
            connector,
            api::GetToken::Connector,
            None,
        )?;

        let call_connector_action = connector_data
            .connector
            .get_flow_type(
                &req.query_params,
                req.json_payload.clone(),
                self.get_payment_action(),
            )
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to decide the response flow")?;

        let (payment_data, _, _, _, _, _) =
            Box::pin(payments_operation_core::<api::PSync, _, _, _, _>(
                state,
                req_state,
                platform,
                &profile,
                operation,
                payment_sync_request,
                get_tracker_response,
                call_connector_action,
                HeaderPayload::default(),
            ))
            .await?;

        Ok(router_types::RedirectPaymentFlowResponse {
            payment_data,
            profile,
        })
    }
    fn generate_response(
        &self,
        payment_flow_response: &Self::PaymentFlowResponse,
    ) -> RouterResult<services::ApplicationResponse<api::RedirectionResponse>> {
        let payment_intent = &payment_flow_response.payment_data.payment_intent;
        let profile = &payment_flow_response.profile;

        let return_url = payment_intent
            .return_url
            .as_ref()
            .or(profile.return_url.as_ref())
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("return url not found in payment intent and profile")?
            .to_owned();

        let return_url = return_url
            .add_query_params(("id", payment_intent.id.get_string_repr()))
            .add_query_params(("status", &payment_intent.status.to_string()));

        let return_url_str = return_url.into_inner().to_string();

        Ok(services::ApplicationResponse::JsonForRedirection(
            api::RedirectionResponse {
                return_url_with_query_params: return_url_str.into(),
            },
        ))
    }

    fn get_payment_action(&self) -> services::PaymentAction {
        services::PaymentAction::PSync
    }
}

#[derive(Clone, Debug)]
pub struct PaymentAuthenticateCompleteAuthorize;

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl PaymentRedirectFlow for PaymentAuthenticateCompleteAuthorize {
    type PaymentFlowResponse = router_types::AuthenticatePaymentFlowResponse;

    #[allow(clippy::too_many_arguments)]
    async fn call_payment_flow(
        &self,
        state: &SessionState,
        req_state: ReqState,
        platform: domain::Platform,
        req: PaymentsRedirectResponseData,
        connector_action: CallConnectorAction,
        connector: String,
        payment_id: id_type::PaymentId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
    ) -> RouterResult<Self::PaymentFlowResponse> {
        let (payment_intent, payment_attempt) = match payment_pre_fetched_info {
            Some(info) => (info.payment_intent, info.payment_attempt),
            None => {
                operations::payment_status::get_payment_intent_payment_attempt(
                    state,
                    &api::PaymentIdType::PaymentIntentId(payment_id.clone()),
                    &platform.get_processor().get_processor_merchant_id(),
                    platform.get_processor().get_key_store(),
                    platform.get_processor().get_storage_scheme(),
                    None,
                )
                .await?
            }
        };
        let payment_pre_fetched_info = Some(operations::PaymentPreFetchedInformation {
            payment_intent: payment_intent.clone(),
            payment_attempt: payment_attempt.clone(),
        });
        let authentication_id = payment_attempt
            .authentication_id
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("missing authentication_id in payment_attempt")?;
        let profile_id = payment_intent
            .profile_id
            .as_ref()
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("missing profile_id in payment_intent")?;
        let business_profile = state
            .accounts_store
            .find_business_profile_by_profile_id(
                platform.get_processor().get_key_store(),
                profile_id,
            )
            .await
            .change_context(errors::ApiErrorResponse::ProfileNotFound {
                id: payment_intent
                    .profile_id
                    .as_ref()
                    .map(|profile_id| profile_id.get_string_repr().to_owned())
                    .unwrap_or_default(),
            })?;
        // Fetching merchant_connector_account to check if pull_mechanism is enabled for 3ds connector

        let authentication_merchant_connector_account = helpers::get_merchant_connector_account(
            state,
            platform.get_processor(),
            None,
            &payment_intent
                .profile_id
                .clone()
                .ok_or(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("missing profile_id in payment_intent")?,
            &payment_attempt
                .authentication_connector
                .ok_or(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("missing authentication connector in payment_intent")?,
            None,
        )
        .await?;
        let is_pull_mechanism_enabled =
            utils::check_if_pull_mechanism_for_external_3ds_enabled_from_connector_metadata(
                authentication_merchant_connector_account
                    .get_metadata()
                    .map(|metadata| metadata.expose()),
            );

        let payment_external_authentication_type =
            if helpers::is_merchant_eligible_authentication_service(platform.get_processor(), state)
                .await?
            {
                payment_attempt.external_threeds_authentication_type
            } else {
                let key_manager_state = &(state).into();
                let authentication = state
                    .store
                    .find_authentication_by_processor_merchant_id_authentication_id(
                        platform.get_processor().get_account().get_id(),
                        &authentication_id,
                        platform.get_processor().get_key_store(),
                        key_manager_state,
                        platform.get_processor().get_account().storage_scheme,
                    )
                    .await
                    .to_not_found_response(errors::ApiErrorResponse::AuthenticationNotFound {
                        id: authentication_id.get_string_repr().to_string(),
                    })?;
                authentication.authentication_type
            };
        let response = if is_pull_mechanism_enabled
            || payment_external_authentication_type
                != Some(common_enums::DecoupledAuthenticationType::Challenge)
        {
            let payment_confirm_req = api::PaymentsRequest {
                payment_id: Some(req.resource_id.clone()),
                merchant_id: req.merchant_id.clone(),
                feature_metadata: Some(api_models::payments::FeatureMetadata {
                    // Complete authorize merges the redirect response with stored payment metadata.
                    multi_currency_processing: None,
                    redirect_response: Some(api_models::payments::RedirectResponse {
                        param: req.param.clone().map(Secret::new),
                        json_payload: Some(
                            req.json_payload
                                .clone()
                                .unwrap_or(serde_json::json!({}))
                                .into(),
                        ),
                    }),
                    search_tags: None,
                    apple_pay_recurring_details: None,
                    pix_additional_details: None,
                    boleto_additional_details: None,
                    pix_automatico_additional_details: None,
                    finix_additional_details: None,
                    skip_call_to_cau: None,
                }),
                ..Default::default()
            };
            let is_setup_mandate = payment_intent.is_setup_mandate();

            let provider_business_profile = helpers::resolve_provider_profile(
                state,
                &platform,
                &business_profile,
            )
            .await
            .inspect_err(|err| {
                logger::error!(resolve_provider_profile_error=?err, "Failed to resolve provider profile for external-vault probe");
            })?;

            let is_external_vault_payment = provider_business_profile
                .external_vault_details
                .is_external_vault_enabled()
                && match payment_attempt.payment_token.as_ref() {
                    Some(token) => read_external_vault_alias_from_temp_locker(
                        state,
                        token,
                        platform.get_processor().get_key_store(),
                    )
                    .await
                    .inspect_err(|err| {
                        logger::error!(read_external_vault_alias_error=?err, "payment_token did not resolve to an external-vault alias (expected for a non-proxied card; check for a genuine Redis failure otherwise)");
                    })
                    .is_ok(),
                    None => false,
                };
            if is_external_vault_payment {
                let payment_token = payment_attempt
                    .payment_token
                    .clone()
                    .ok_or(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "payment_token missing on attempt for external vault 3DS redirect completion",
                    )?;

                let external_vault_req = api::PaymentsRequest {
                    payment_id: Some(req.resource_id.clone()),
                    merchant_id: req.merchant_id.clone(),
                    payment_token: Some(payment_token),
                    payment_method: Some(common_enums::PaymentMethod::Card),
                    payment_method_type: payment_attempt.payment_method_type,
                    ..Default::default()
                };
                Box::pin(external_vault_proxy_for_payments_core::<
                    api::ExternalVaultProxy,
                    api::PaymentsResponse,
                    _,
                    _,
                    _,
                    PaymentData<api::ExternalVaultProxy>,
                >(
                    state.clone(),
                    req_state,
                    platform.clone(),
                    payment_intent.profile_id.clone(),
                    PaymentExternalVaultProxyConfirm,
                    external_vault_req,
                    services::api::AuthFlow::Merchant,
                    connector_action,
                    None,
                    HeaderPayload::with_source(enums::PaymentSource::ExternalAuthenticator),
                    None,
                ))
                .await?
            } else if is_setup_mandate {
                Box::pin(payments_core::<
                    api::SetupMandate,
                    api::PaymentsResponse,
                    _,
                    _,
                    _,
                    _,
                >(
                    state.clone(),
                    req_state,
                    platform.clone(),
                    None,
                    PaymentConfirm,
                    payment_confirm_req,
                    services::api::AuthFlow::Merchant,
                    connector_action,
                    None,
                    None,
                    HeaderPayload::with_source(enums::PaymentSource::ExternalAuthenticator),
                    payment_pre_fetched_info,
                ))
                .await?
            } else {
                Box::pin(payments_core::<
                    api::Authorize,
                    api::PaymentsResponse,
                    _,
                    _,
                    _,
                    _,
                >(
                    state.clone(),
                    req_state,
                    platform.clone(),
                    None,
                    PaymentConfirm,
                    payment_confirm_req,
                    services::api::AuthFlow::Merchant,
                    connector_action,
                    None,
                    None,
                    HeaderPayload::with_source(enums::PaymentSource::ExternalAuthenticator),
                    payment_pre_fetched_info,
                ))
                .await?
            }
        } else {
            let payment_sync_req = api::PaymentsRetrieveRequest {
                resource_id: req.resource_id,
                merchant_id: req.merchant_id,
                param: req.param,
                force_sync: req.force_sync,
                connector: req.connector,
                merchant_connector_details: req.creds_identifier.map(|creds_id| {
                    api::MerchantConnectorDetailsWrap {
                        creds_identifier: creds_id,
                        encoded_data: None,
                    }
                }),
                client_secret: None,
                expand_attempts: None,
                expand_captures: None,
                all_keys_required: None,
            };
            Box::pin(
                payments_core::<api::PSync, api::PaymentsResponse, _, _, _, _>(
                    state.clone(),
                    req_state,
                    platform.clone(),
                    None,
                    PaymentStatus,
                    payment_sync_req,
                    services::api::AuthFlow::Merchant,
                    connector_action,
                    None,
                    None,
                    HeaderPayload::default(),
                    payment_pre_fetched_info,
                ),
            )
            .await?
        };
        let payments_response = match response {
            services::ApplicationResponse::Json(response) => Ok(response),
            services::ApplicationResponse::JsonWithHeaders((response, _)) => Ok(response),
            _ => Err(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to get the response in json"),
        }?;
        // When intent status is RequiresCustomerAction, Set poll_id in redis to allow the fetch status of poll through retrieve_poll_status api from client
        if payments_response.status == common_enums::IntentStatus::RequiresCustomerAction {
            let req_poll_id = core_utils::get_external_authentication_request_poll_id(&payment_id);
            let poll_id = core_utils::get_poll_id(
                platform.get_processor().get_account().get_id(),
                req_poll_id.clone(),
            );
            let redis_conn = state
                .store
                .get_redis_conn()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to get redis connection")?;
            redis_conn
                .set_key_with_expiry(
                    &poll_id.into(),
                    api_models::poll::PollStatus::Pending.to_string(),
                    consts::POLL_ID_TTL,
                )
                .await
                .change_context(errors::StorageError::KVError)
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to add poll_id in redis")?;
        };
        let connector_enum = common_enums::connector_enums::Connector::from_str(&connector)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid connector name")?;
        let merchant_id = platform.get_processor().get_processor_merchant_id();
        let dimensions = Dimensions::new()
            .with_processor_merchant_id(merchant_id.clone())
            .with_connector(connector_enum);
        let poll_config = dimensions
            .get_poll_config_external_three_ds(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                Some(&payment_id),
            )
            .await;
        let profile_id = payments_response
            .profile_id
            .as_ref()
            .get_required_value("profile_id")?;
        let business_profile = state
            .accounts_store
            .find_business_profile_by_profile_id(
                platform.get_processor().get_key_store(),
                profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })?;
        Ok(router_types::AuthenticatePaymentFlowResponse {
            payments_response,
            poll_config,
            business_profile,
        })
    }
    fn generate_response(
        &self,
        payment_flow_response: &Self::PaymentFlowResponse,
        payment_id: id_type::PaymentId,
        connector: String,
        _state: &SessionState,
    ) -> RouterResult<services::ApplicationResponse<api::RedirectionResponse>> {
        let payments_response = &payment_flow_response.payments_response;
        let redirect_response = helpers::get_handle_response_url(
            payment_id.clone(),
            &payment_flow_response.business_profile,
            payments_response,
            connector.clone(),
        )?;
        // html script to check if inside iframe, then send post message to parent for redirection else redirect self to return_url
        let html = core_utils::get_html_redirect_response_for_external_authentication(
            redirect_response.return_url_with_query_params,
            payments_response,
            payment_id,
            &payment_flow_response.poll_config,
        )?;
        Ok(services::ApplicationResponse::Form(Box::new(
            services::RedirectionFormData {
                callback_url: None,
                redirect_form: services::RedirectForm::Html { html_data: html },
                payment_method_data: None,
                amount: payments_response.amount.to_string(),
                currency: payments_response.currency.clone(),
            },
        )))
    }

    fn get_payment_action(&self) -> services::PaymentAction {
        services::PaymentAction::PaymentAuthenticateCompleteAuthorize
    }
}

fn set_decrypted_wallet_payment_method_data<F, D>(token: &PaymentMethodToken, payment_data: &mut D)
where
    F: Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    let wallet_data = payment_data
        .get_payment_method_data()
        .and_then(|pmd| pmd.get_wallet_data());

    if let Some(wallet_data) = wallet_data {
        let updated_pmd = match (token, wallet_data) {
            (
                PaymentMethodToken::ApplePayDecrypt(decrypted_data),
                domain::WalletData::ApplePay(apple_pay_data),
            ) => Some(domain::PaymentMethodData::Wallet(
                domain::WalletData::ApplePay(domain::ApplePayWalletData {
                    payment_data: common_payments_types::ApplePayPaymentData::Decrypted(
                        (**decrypted_data).clone(),
                    ),
                    ..apple_pay_data.clone()
                }),
            )),
            (
                PaymentMethodToken::GooglePayDecrypt(decrypted_data),
                domain::WalletData::GooglePay(google_pay_data),
            ) => Some(domain::PaymentMethodData::Wallet(
                domain::WalletData::GooglePay(domain::GooglePayWalletData {
                    tokenization_data: common_payments_types::GpayTokenizationData::Decrypted(
                        (**decrypted_data).clone(),
                    ),
                    ..google_pay_data.clone()
                }),
            )),
            _ => None,
        };
        updated_pmd.map(|pmd| payment_data.set_payment_method_data(Some(pmd)));
    }
}

#[cfg(feature = "v1")]
struct WalletConfirmRouting<'a> {
    dimensions: &'a DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    eligible_connectors: Option<&'a Vec<enums::RoutableConnectors>>,
    customer: Option<&'a domain::Customer>,
    merchant_connector_account: Option<&'a helpers::MerchantConnectorAccountType>,
}

#[cfg(feature = "v1")]
async fn override_wallet_session_connector<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_data: &mut D,
    connector: &mut Option<ConnectorCallType>,
    token: Option<&PaymentMethodToken>,
    routing: Option<WalletConfirmRouting<'_>>,
) where
    F: Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Sync,
{
    let Some(routing) = routing else {
        return;
    };
    let wallet_type = match token {
        Some(PaymentMethodToken::ApplePayDecrypt(_)) => enums::PaymentMethodType::ApplePay,
        Some(PaymentMethodToken::GooglePayDecrypt(_)) => enums::PaymentMethodType::GooglePay,
        _ => return,
    };
    let Some(connectors) = routing::wallet_issuer::route_wallet_confirmation(
        state,
        processor,
        business_profile,
        payment_data,
        wallet_type,
        &routing,
    )
    .await
    else {
        return;
    };
    let Some(selected) = connectors.first() else {
        return;
    };
    let selected_customer_id = routing
        .customer
        .zip(selected.merchant_connector_id.as_ref())
        .and_then(|(customer, mca_id)| customer.get_connector_customer_id(mca_id.get_string_repr()))
        .map(String::from);
    payment_data.set_connector_customer_id(selected_customer_id);
    payment_data.set_connector_in_payment_attempt(Some(selected.connector_name.to_string()));
    payment_data.set_merchant_connector_id_in_attempt(selected.merchant_connector_id.clone());
    payment_data.set_routing_approach_in_attempt(Some(enums::RoutingApproach::RuleBasedRouting));
    *connector = Some(ConnectorCallType::Retryable(
        connectors.into_iter().map(Into::into).collect(),
    ));
}

#[cfg(feature = "v1")]
async fn get_decrypted_wallet_pm_token_and_set_pm_data<F, Req, D>(
    operation: &BoxedOperation<'_, F, Req, D>,
    state: &SessionState,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    payment_data: &mut D,
    connector: Option<&ConnectorCallType>,
) -> RouterResult<(
    Option<PaymentMethodToken>,
    Option<helpers::MerchantConnectorAccountType>,
)>
where
    F: Send + Clone + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    // The wallet predecrypt must run whenever this call will reach the connector:
    // the standalone Confirm operation, and equally a one-shot PaymentCreate with
    // confirm=true (which otherwise ships the still-encrypted wallet token to the
    // connector tokenization step).
    let is_confirm_operation = is_operation_confirm(operation)
        || matches!(
            (
                format!("{operation:?}").as_str(),
                payment_data.get_payment_attempt().confirm,
            ),
            ("PaymentCreate", true)
        );
    if is_confirm_operation
        && payment_data.get_payment_attempt().payment_method
            == Some(storage_enums::PaymentMethod::Wallet)
        && payment_data.get_payment_method_data().is_some()
    {
        let wallet_type = payment_data
            .get_payment_attempt()
            .payment_method_type
            .get_required_value("payment_method_type")?;

        let wallet: Box<dyn WalletFlow<F, D>> = match wallet_type {
            storage_enums::PaymentMethodType::ApplePay => Box::new(ApplePayWallet),
            storage_enums::PaymentMethodType::Paze => Box::new(PazeWallet),
            storage_enums::PaymentMethodType::GooglePay => Box::new(GooglePayWallet),
            _ => return Ok((None, None)),
        };

        let merchant_connector_account =
            get_merchant_connector_account_for_wallet_decryption_flow::<F, D>(
                state,
                platform,
                payment_data,
                connector,
            )
            .await?;
        // Check if the wallet has already decrypted the token from the payment data and support_predecrypted_token is true.
        // If a pre-decrypted token is available, check if it is enabled in mca and use it directly to avoid redundant decryption.

        if let Some(predecrypted_token) =
            wallet.check_predecrypted_token(payment_data, &merchant_connector_account)?
        {
            logger::debug!("Using predecrypted token for wallet");
            return Ok((Some(predecrypted_token), Some(merchant_connector_account)));
        }

        let decide_wallet_flow = wallet
            .decide_wallet_flow(
                state,
                payment_data,
                &merchant_connector_account,
                business_profile,
                platform.get_processor(),
            )
            .await
            .attach_printable("Failed to decide wallet flow")?;

        match decide_wallet_flow {
            Some(payment_price_data) => {
                let token = wallet
                    .decrypt_wallet_token(&payment_price_data, payment_data)
                    .await
                    .attach_printable("Failed to decrypt Wallet token")?;

                set_decrypted_wallet_payment_method_data(&token, payment_data);

                Ok((Some(token), Some(merchant_connector_account)))
            }
            None => Ok((None, Some(merchant_connector_account))),
        }
    } else {
        Ok((None, None))
    }
}

#[cfg(feature = "v1")]
pub async fn get_merchant_connector_account_for_wallet_decryption_flow<F, D>(
    state: &SessionState,
    platform: &domain::Platform,
    payment_data: &mut D,
    connector_call_type_optional: Option<&ConnectorCallType>,
) -> RouterResult<helpers::MerchantConnectorAccountType>
where
    F: Send + Clone + Sync,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    let connector_call_type = connector_call_type_optional
        .get_required_value("connector_call_type")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let connector_routing_data = match connector_call_type {
        ConnectorCallType::PreDetermined(connector_routing_data) => connector_routing_data,
        ConnectorCallType::Retryable(connector_routing_data) => connector_routing_data
            .first()
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Found no connector routing data in retryable call")?,
        ConnectorCallType::SessionMultiple(_session_connector_data) => {
            return Err(errors::ApiErrorResponse::InternalServerError).attach_printable(
                "SessionMultiple connector call type is invalid in confirm calls",
            );
        }
    };

    construct_profile_id_and_get_mca(
        state,
        platform.get_processor(),
        payment_data,
        &connector_routing_data
            .connector_data
            .connector_name
            .to_string(),
        connector_routing_data
            .connector_data
            .merchant_connector_id
            .as_ref(),
        false,
    )
    .await
}

pub struct ConnectorServiceIntermediateState<F, RouterDReq> {
    pub router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    pub connector_request: Option<services::Request>,
    pub should_continue_further: bool,
    pub gateway_context: gateway_context::RouterGatewayContext,
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn call_connector_service<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    processor: &domain::Processor,
    initiator: Option<&domain::Initiator>,
    business_profile: &domain::Profile,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    connector_customer_map: Option<&pii::SecretSerdeValue>,
    call_connector_action: CallConnectorAction,
    validate_result: &operations::ValidateResult,
    schedule_time: Option<time::PrimitiveDateTime>,
    is_retry_payment: bool,
    merchant_connector_account: helpers::MerchantConnectorAccountType,
    mut router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    tokenization_action: TokenizationAction,
    context: gateway_context::RouterGatewayContext,
) -> RouterResult<(
    Option<storage::CustomerUpdate>,
    ConnectorServiceIntermediateState<F, RouterDReq>,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector: services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>
        + Send
        + Sync,
{
    let saved_card_cit = payment_data.is_saved_card_cit() && is_operation_confirm(operation);
    if saved_card_cit && context.execution_path.is_direct_gateway() {
        return Err(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration.into());
    }

    let add_access_token_result = router_data
        .add_access_token(
            state,
            &connector,
            processor,
            payment_data.get_creds_identifier(),
            &context,
        )
        .await?;

    let should_continue_further = access_token::update_router_data_with_access_token_result(
        &add_access_token_result,
        &mut router_data,
        &call_connector_action,
    );

    // AuthorizeSessionTokenFlow needs access token to be added in router data before creating session token, as the session token creation might require access token in headers for some connectors(like Santander)
    router_data
        .add_session_token(state, &connector, &context)
        .await?;

    // Balance check flow for payment methods like Giftcard, Voucher etc.
    let should_continue_further = if should_continue_further {
        let balance_check_response = router_data
            .balance_check_flow(state, &connector, &context)
            .await?;
        match balance_check_response.balance_check_result {
            Ok(balance_check_result) => router_data.payment_method_balance = balance_check_result,
            Err(err) => router_data.response = Err(err),
        }
        balance_check_response.should_continue_payment
    } else {
        should_continue_further
    };

    let should_continue_further = match router_data
        .create_order_at_connector(state, &connector, should_continue_further, &context)
        .await?
    {
        Some(create_order_response) => {
            if let Ok(order_id) = create_order_response.clone().create_order_result {
                payment_data.set_connector_response_reference_id(Some(order_id.clone()))
            }

            // Set the response in routerdata response to carry forward
            router_data
                .update_router_data_with_create_order_response(create_order_response.clone());
            create_order_response.should_continue_further
        }
        // If create order is not required, then we can proceed with further processing
        None => should_continue_further,
    };

    let (mut router_data, should_continue_further) = if should_continue_further {
        router_data
            .settlement_split_call(state, &connector, &context)
            .await?
    } else {
        (router_data, should_continue_further)
    };

    let updated_customer = Box::pin(call_create_connector_customer_if_required(
        state,
        connector_customer_map,
        processor,
        initiator,
        business_profile,
        &merchant_connector_account,
        payment_data,
        router_data.access_token.as_ref(),
        &context,
    ))
    .await?;

    if let Some(connector_customer_id) = core_utils::get_connector_customer_id(
        &state.conf,
        &connector.connector_name.to_string(),
        payment_data.get_connector_customer_id(),
        &payment_data.get_payment_intent().customer_id,
        &payment_data.get_payment_method_info().cloned(),
        payment_data.get_payment_attempt(),
    )? {
        router_data.connector_customer = Some(connector_customer_id);
    }

    // The saved card token belongs to the routed account, not the payment session.
    if !saved_card_cit {
        router_data.payment_method_token = payment_data.get_payment_method_token().cloned();
    }

    let payment_method_token_response = router_data
        .add_payment_method_token(
            state,
            &connector,
            &tokenization_action,
            should_continue_further,
            &context,
        )
        .await?;

    let should_continue_further = tokenization::update_router_data_with_payment_method_token_result(
        payment_method_token_response,
        &mut router_data,
        is_retry_payment,
        should_continue_further,
    );

    let (router_data, should_continue_further) = if should_continue_further {
        router_data
            .pre_authentication_step(state, &connector, &context)
            .await?
    } else {
        (router_data, false)
    };
    let (router_data, should_continue_further) = if should_continue_further {
        router_data
            .authentication_step(state, &connector, &context)
            .await?
    } else {
        (router_data, false)
    };
    let (mut router_data, should_continue_further) = if should_continue_further {
        router_data
            .post_authentication_step(state, &connector, &context)
            .await?
    } else {
        (router_data, false)
    };

    let session_token = match router_data.response.to_owned() {
        Ok(router_types::PaymentsResponseData::PreProcessingResponse {
            session_token: Some(token),
            ..
        }) => Some(token),
        Ok(router_types::PaymentsResponseData::PaymentsCreateOrderResponse {
            session_token: Some(token),
            ..
        }) => Some(token),
        _ => None,
    };

    if let Some(token) = session_token {
        payment_data.push_sessions_token(token);
    };

    // In case of authorize flow, pre-task and post-tasks are being called in build request
    // if we do not want to proceed further, then the function will return Ok(None, false)
    let (connector_request, should_continue_further) = if should_continue_further {
        // Check if the actual flow specific request can be built with available data only for direct gateway
        if context.execution_path.is_direct_gateway() {
            router_data
                .build_flow_specific_connector_request(
                    state,
                    &connector,
                    call_connector_action.clone(),
                )
                .await?
        } else {
            (None, should_continue_further)
        }
    } else {
        (None, false)
    };

    if should_add_task_to_process_tracker(payment_data) {
        operation
            .to_domain()?
            .add_task_to_process_tracker(
                state,
                payment_data.get_payment_attempt(),
                validate_result.requeue,
                schedule_time,
            )
            .await
            .map_err(|error| logger::error!(process_tracker_error=?error))
            .ok();
    }

    Ok((
        updated_customer,
        ConnectorServiceIntermediateState {
            router_data,
            connector_request,
            should_continue_further,
            gateway_context: context,
        },
    ))
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn complete_connector_service<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    processor: &domain::Processor,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    business_profile: &domain::Profile,
    return_raw_connector_response: Option<bool>,
    connector: &api::ConnectorData,
    call_connector_action: CallConnectorAction,
    merchant_connector_account: helpers::MerchantConnectorAccountType,
    req_state: ReqState,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    call_connector_service_response: ConnectorServiceIntermediateState<F, RouterDReq>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<(
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    helpers::MerchantConnectorAccountType,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector: services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>
        + Send
        + Sync,
{
    // Update payment trackers
    let (_, new_payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            state,
            req_state,
            processor,
            payment_data.clone(),
            frm_suggestion,
            header_payload.clone(),
            dimensions,
        )
        .await?;
    *payment_data = new_payment_data;

    let router_data = call_connector_service_response.router_data;
    let gateway_context = call_connector_service_response.gateway_context;
    let router_data = if call_connector_service_response.should_continue_further {
        // The status of payment_attempt and intent will be updated in the previous step
        // update this in router_data.
        // This is added because few connector integrations do not update the status,
        // and rely on previous status set in router_data
        let mut router_data = router_data;
        router_data.status = payment_data.get_payment_attempt().status;
        router_data
            .decide_flows(
                state,
                connector,
                call_connector_action,
                call_connector_service_response.connector_request,
                business_profile,
                header_payload.clone(),
                return_raw_connector_response,
                gateway_context.clone(),
            )
            .await
    } else {
        Ok(router_data)
    }?;

    let should_continue_payment = router_data.response.is_ok();

    // Call push notification step after the authorize/setup mandate flow completes
    let (router_data, _should_continue_trigger) = if should_continue_payment {
        router_data
            .push_notification_step(state, connector, &gateway_context)
            .await?
    } else {
        (router_data, false)
    };

    // Call generate QR step after the authorize/setup mandate flow completes
    let (router_data, _should_continue_generate_qr) = if should_continue_payment {
        router_data
            .generate_qr_step(state, connector, &gateway_context)
            .await?
    } else {
        (router_data, false)
    };

    Ok((router_data, merchant_connector_account))
}

#[cfg(feature = "v1")]
/// Records the capture method this attempt is sent to the connector with, in
/// `applied_overrides.capture_method_applied`.
///
/// That is the requested `capture_method`, except when the connector routing chose does not
/// support it and the profile has `auto_fallback_capture_method` enabled: then `automatic` is
/// used instead, provided the connector supports it. Support is decided by both the connector's
/// capture validation and its declared `supported_capture_methods` for this payment method
/// type. When it does not, the requested method is kept and connector validation rejects the
/// payment as it does today. `capture_method` itself
/// always keeps what the merchant requested, so a retry on another connector re-evaluates it.
///
/// No fallback while a post-FRM capture hold is in place (`post_frm_capture_hold`): the hold
/// keeps the payment authorised-only until FRM decides whether to capture, so a connector that
/// cannot hold must reject the payment rather than take the money first. The hold is passed in
/// because `frm_message` is only populated after the connector call in the post-FRM flow.
fn apply_auto_fallback_capture_method<F, D>(
    payment_data: &mut D,
    connector: &api::ConnectorData,
    business_profile: &domain::Profile,
    post_frm_capture_hold: bool,
) where
    F: Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    use crate::services::api::ConnectorValidation;

    let is_enabled = business_profile
        .auto_fallback_capture_method
        .is_some_and(common_enums::AutoFallbackCaptureMethod::is_enabled);
    let attempt = payment_data.get_payment_attempt();
    let requested = attempt.capture_method.unwrap_or_default();
    let fallback = common_enums::AutoFallbackCaptureMethod::FALLBACK;

    let should_fall_back = is_enabled
        && !post_frm_capture_hold
        && requested != fallback
        && attempt.payment_method.is_some_and(|payment_method| {
            // Some connectors override `validate_connector_against_payment_request` with a check
            // that ignores the payment method type, so their `supported_capture_methods`
            // declaration is consulted too: a capture method counts as supported only when
            // neither source rejects it.
            let declared_capture_methods = connector
                .connector
                .get_supported_payment_methods()
                .and_then(|supported| supported.get(&payment_method))
                .zip(attempt.payment_method_type)
                .and_then(|(by_type, payment_method_type)| by_type.get(&payment_method_type))
                .map(|details| &details.supported_capture_methods);
            let is_supported = |capture_method| {
                declared_capture_methods.is_none_or(|declared| declared.contains(&capture_method))
                    && connector
                        .connector
                        .validate_connector_against_payment_request(
                            Some(capture_method),
                            payment_method,
                            attempt.payment_method_type,
                        )
                        .is_ok()
            };
            !is_supported(requested) && is_supported(fallback)
        });

    let applied = if should_fall_back {
        logger::info!(
            payment_id = ?attempt.payment_id,
            connector = %core_routing::format_connector_for_logging(
                connector.connector_name,
                connector.merchant_connector_id.as_ref(),
            ),
            payment_method_type = ?attempt.payment_method_type,
            %requested,
            %fallback,
            "capture method not supported by connector; falling back as auto_fallback_capture_method is enabled"
        );
        metrics::AUTO_FALLBACK_CAPTURE_METHOD_APPLIED.add(
            1,
            router_env::metric_attributes!(
                ("connector", connector.connector_name.to_string()),
                ("requested", requested.to_string()),
                ("applied", fallback.to_string()),
            ),
        );
        fallback
    } else {
        requested
    };

    payment_data.set_applied_overrides_in_attempt(Some(common_types::payments::AppliedOverrides {
        capture_method_applied: Some(applied),
    }));
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn call_connector_service_prerequisites<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    validate_result: &operations::ValidateResult,
    business_profile: &domain::Profile,
    should_retry_with_pan: bool,
    routing_decision: Option<routing_helpers::RoutingDecisionData>,
    feature_config: &core_utils::FeatureConfig,
    post_frm_capture_hold: bool,
) -> RouterResult<(
    helpers::MerchantConnectorAccountType,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    TokenizationAction,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Clone + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>:
        Feature<F, RouterDReq> + Send + Clone,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let dimensions = Dimensions::new()
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id());

    let merchant_connector_account = construct_profile_id_and_get_mca(
        state,
        platform.get_processor(),
        payment_data,
        &connector.connector_name.to_string(),
        connector.merchant_connector_id.as_ref(),
        false,
    )
    .await?;

    let customer_acceptance = payment_data
        .get_payment_attempt()
        .customer_acceptance
        .clone();

    if is_pre_network_tokenization_enabled(
        state,
        business_profile,
        customer_acceptance,
        connector.connector_name,
    ) {
        let payment_method_data = payment_data.get_payment_method_data();
        let customer_id = payment_data.get_payment_intent().customer_id.clone();

        if let (Some(domain::PaymentMethodData::Card(card_data)), Some(customer_id)) =
            (payment_method_data, customer_id)
        {
            let request_skip_call_to_cau = match payment_data
                .get_payment_intent()
                .get_optional_feature_metadata()
            {
                Ok(feature_metadata) => {
                    feature_metadata.and_then(|feature_metadata| feature_metadata.skip_call_to_cau)
                }
                Err(error) => {
                    logger::error!(
                        ?error,
                        "Failed to parse feature metadata from payment intent"
                    );
                    None
                }
            };
            let skip_call_to_cau = tokenization::resolve_skip_call_to_cau(
                state,
                &dimensions,
                Some(&platform.get_provider().get_account().organization_id),
                request_skip_call_to_cau,
            )
            .await;

            let vault_operation = Box::pin(get_vault_operation_for_pre_network_tokenization(
                state,
                customer_id,
                card_data,
                skip_call_to_cau,
            ))
            .await;
            match vault_operation {
                payments::VaultOperation::SaveCardAndNetworkTokenData(
                    card_and_network_token_data,
                ) => {
                    payment_data.set_vault_operation(
                        payments::VaultOperation::SaveCardAndNetworkTokenData(Box::new(
                            *card_and_network_token_data.clone(),
                        )),
                    );

                    payment_data.set_payment_method_data(Some(
                        domain::PaymentMethodData::NetworkToken(
                            card_and_network_token_data
                                .network_token
                                .network_token_data
                                .clone(),
                        ),
                    ));
                }
                payments::VaultOperation::SaveCardData(card_data_for_vault) => payment_data
                    .set_vault_operation(payments::VaultOperation::SaveCardData(
                        card_data_for_vault.clone(),
                    )),
                payments::VaultOperation::ExistingVaultData(_) => (),
            }
        }
    }

    if let Some(network_token_data) = Box::pin(network_tokenization::evaluate_and_fetch_altid(
        state,
        payment_data.get_payment_method_data(),
        payment_data.get_payment_intent().currency,
        &connector.connector_name,
        payment_data
            .get_payment_attempt()
            .customer_acceptance
            .is_none(),
        payment_data.get_payment_intent().amount,
        business_profile,
    ))
    .await?
    {
        payment_data.set_payment_method_data(Some(domain::PaymentMethodData::NetworkToken(
            network_token_data,
        )));
    }

    if payment_data
        .get_payment_attempt()
        .merchant_connector_id
        .is_none()
    {
        payment_data.set_merchant_connector_id_in_attempt(merchant_connector_account.get_mca_id());
    }

    if payment_data
        .get_payment_attempt()
        .account_information
        .as_ref()
        .is_none_or(|information| information.connector_label.is_none())
    {
        payment_data.set_account_information_in_attempt(Some(
            MerchantConnectorAccountInformation {
                connector_label: merchant_connector_account.get_connector_label(),
            },
        ));
    }

    operation
        .to_domain()?
        .populate_payment_data(
            state,
            payment_data,
            platform.get_processor(),
            business_profile,
            &connector,
        )
        .await?;

    // Internal surcharge only; external surcharge is prepared before connector selection.
    populate_surcharge_details(state, business_profile, payment_data).await?;

    let saved_card_cit = payment_data.is_saved_card_cit() && is_operation_confirm(operation);
    let tokenization_action = if saved_card_cit {
        TokenizationAction::SkipConnectorTokenization
    } else {
        let (pd, action) = Box::pin(get_connector_tokenization_action_when_confirm_true(
            state,
            operation,
            payment_data,
            validate_result,
            platform,
            business_profile,
            should_retry_with_pan,
            feature_config,
            &connector,
            &merchant_connector_account,
            <RouterData<F, RouterDReq, router_types::PaymentsResponseData> as Feature<
                F,
                RouterDReq,
            >>::single_use_token_flow(),
        ))
        .await?;
        *payment_data = pd;
        action
    };

    // This is used to apply any kind of routing decision to the required data,
    // before the call to `connector` is made.
    routing_decision.map(|decision| decision.apply_routing_decision(payment_data));

    // Validating the blocklist guard and generate the fingerprint
    blocklist_guard(
        state,
        platform.get_processor(),
        &dimensions,
        operation,
        payment_data,
        business_profile,
    )
    .await?;

    apply_auto_fallback_capture_method(
        payment_data,
        &connector,
        business_profile,
        post_frm_capture_hold,
    );

    let merchant_recipient_data = payment_data
        .get_merchant_recipient_data(
            state,
            platform.get_processor(),
            &merchant_connector_account,
            &connector,
        )
        .await?;

    // Resolve the credential for this attempt only. A retry can use another account.
    let attempt = saved_card_cit
        .then(|| {
            prepare_saved_card_cit(
                payment_data.clone(),
                &connector,
                &merchant_connector_account,
            )
        })
        .transpose()?;
    let router_data = attempt
        .as_ref()
        .unwrap_or(payment_data)
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            business_profile,
            &merchant_connector_account,
            merchant_recipient_data,
            None,
            payment_data.get_payment_attempt().payment_method,
            payment_data.get_payment_attempt().payment_method_type,
        )
        .await?;

    let connector_request_reference_id = router_data.connector_request_reference_id.clone();
    payment_data
        .set_connector_request_reference_id_in_payment_attempt(connector_request_reference_id);

    Ok((merchant_connector_account, router_data, tokenization_action))
}

#[cfg(feature = "v1")]
fn prepare_saved_card_cit<F, D>(
    mut attempt: D,
    connector: &api::ConnectorData,
    account: &helpers::MerchantConnectorAccountType,
) -> RouterResult<D>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    use hyperswitch_interfaces::api::SavedCardCitCredential;

    let pm = attempt
        .get_payment_method_info()
        .filter(|pm| pm.get_payment_method_type() == Some(storage_enums::PaymentMethod::Card))
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)?;
    match (
        connector.connector.saved_card_cit_credential(),
        attempt.get_payment_method_data(),
    ) {
        (
            Some(SavedCardCitCredential::Card),
            Some(domain::PaymentMethodData::CardWithOptionalCVC(_)),
        )
        | (
            Some(SavedCardCitCredential::NetworkToken),
            Some(domain::PaymentMethodData::NetworkToken(_)),
        ) => return Ok(attempt),
        (Some(SavedCardCitCredential::ProcessorToken), _) => (),
        _ => return Err(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration.into()),
    }

    let mca_id = account
        .get_mca_id()
        .get_required_value("merchant_connector_id")?;
    let references = pm
        .get_common_mandate_reference()
        .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let record = references
        .payments
        .as_ref()
        .and_then(|payments| payments.active_for_account(&mca_id))
        .ok_or_else(|| errors::ApiErrorResponse::MandateValidationFailed {
            reason: "No active saved card token for this connector account".into(),
        })?;
    attempt.set_recurring_mandate_payment_data(
        hyperswitch_domain_models::router_data::RecurringMandatePaymentData {
            network_transaction_id: pm.network_transaction_id.clone(),
            ..record.into()
        },
    );
    attempt.set_pm_token(record.connector_mandate_id.clone());
    attempt.set_payment_method_data(Some(domain::PaymentMethodData::MandatePayment));
    Ok(attempt)
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn decide_unified_connector_service_call<'a, F, RouterDReq, ApiRequest, D>(
    state: &'a SessionState,
    processor: &'a domain::Processor,
    initiator: Option<&'a domain::Initiator>,
    connector: api::ConnectorData,
    operation: &'a BoxedOperation<'a, F, ApiRequest, D>,
    payment_data: &'a mut D,
    connector_customer_map: Option<&pii::SecretSerdeValue>,
    call_connector_action: CallConnectorAction,
    shadow_ucs_call_connector_action: Option<CallConnectorAction>,
    validate_result: &'a operations::ValidateResult,
    schedule_time: Option<time::PrimitiveDateTime>,
    header_payload: HeaderPayload,
    business_profile: &'a domain::Profile,
    is_retry_payment: bool,
    merchant_connector_account: helpers::MerchantConnectorAccountType,
    router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    tokenization_action: TokenizationAction,
) -> RouterResult<(
    Option<storage::CustomerUpdate>,
    ConnectorServiceIntermediateState<F, RouterDReq>,
    SessionState,
)>
where
    F: Send + Clone + Sync + Debug + 'static,
    RouterDReq: Send + Sync + Clone + 'static + serde::Serialize,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>:
        Feature<F, RouterDReq> + Send + Clone + serde::Serialize,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    // Extract previous gateway from payment data
    let previous_gateway = extract_gateway_system_from_payment_intent(payment_data);

    let (execution_path, updated_state, rollout_result) =
        Box::pin(should_call_unified_connector_service(
            state,
            processor,
            &router_data,
            previous_gateway,
            call_connector_action.clone(),
            shadow_ucs_call_connector_action.clone(),
            common_enums::TransactionType::Payment,
        ))
        .await?;

    let lineage_ids = grpc_client::LineageIds::new(
        business_profile.merchant_id.clone(),
        business_profile.get_id().clone(),
    );

    let execution_mode = match execution_path {
        ExecutionPath::UnifiedConnectorService => ExecutionMode::Primary,
        ExecutionPath::ShadowUnifiedConnectorService => ExecutionMode::Shadow,
        // ExecutionMode is irrelevant for Direct path in this context
        ExecutionPath::Direct => ExecutionMode::NotApplicable,
    };

    let gateway_context = gateway_context::RouterGatewayContext {
        creds_identifier: payment_data.get_creds_identifier().map(|id| id.to_string()),
        processor: processor.clone(),
        header_payload: header_payload.clone(),
        lineage_ids,
        merchant_connector_account: merchant_connector_account.clone(),
        execution_path,
        kill_switch_enabled: rollout_result.kill_switch_enabled,
        kill_switch_threshold: rollout_result.kill_switch_threshold,
        connector_decline_threshold: rollout_result.connector_decline_threshold,
        rollout_scope: rollout_result.rollout_scope.clone(),
        execution_mode,
    };

    if core_utils::get_flow_name::<F>().unwrap_or_default() != "PSync" {
        update_gateway_system_in_feature_metadata(
            payment_data,
            gateway_context.get_gateway_system(),
        )?;
    }
    let (updated_customer, call_connector_service_response) = Box::pin(call_connector_service(
        &updated_state,
        processor,
        initiator,
        business_profile,
        connector,
        operation,
        payment_data,
        connector_customer_map,
        call_connector_action,
        validate_result,
        schedule_time,
        is_retry_payment,
        merchant_connector_account,
        router_data,
        tokenization_action,
        gateway_context,
    ))
    .await?;

    Ok((
        updated_customer,
        call_connector_service_response,
        updated_state,
    ))
}

#[cfg(feature = "v2")]
async fn record_time_taken_with<F, Fut, R>(f: F) -> RouterResult<R>
where
    F: FnOnce() -> Fut,
    Fut: future::Future<Output = RouterResult<R>>,
{
    let stime = Instant::now();
    let result = f().await;
    let etime = Instant::now();
    let duration = etime.saturating_duration_since(stime);
    tracing::info!(duration = format!("Duration taken: {}", duration.as_millis()));
    result
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn call_connector_service<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    processor: &domain::Processor,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    call_connector_action: CallConnectorAction,
    schedule_time: Option<time::PrimitiveDateTime>,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    business_profile: &domain::Profile,
    is_retry_payment: bool,
    should_retry_with_pan: bool,
    return_raw_connector_response: Option<bool>,
    merchant_connector_account_type_details: domain::MerchantConnectorAccountTypeDetails,
    mut router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    tokenization_action: TokenizationAction,
    gateway_context: gateway_context::RouterGatewayContext,
) -> RouterResult<ConnectorServiceIntermediateState<F, RouterDReq>>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector: services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>
        + Send
        + Sync,
{
    let add_access_token_result = router_data
        .add_access_token(
            state,
            &connector,
            processor,
            payment_data.get_creds_identifier(),
            &gateway_context,
        )
        .await?;

    let should_continue_further = access_token::update_router_data_with_access_token_result(
        &add_access_token_result,
        &mut router_data,
        &call_connector_action,
    );

    router_data
        .add_session_token(state, &connector, &gateway_context)
        .await?;

    let payment_method_token_response = router_data
        .add_payment_method_token(
            state,
            &connector,
            &tokenization_action,
            should_continue_further,
            &gateway_context,
        )
        .await?;
    let should_continue_further = tokenization::update_router_data_with_payment_method_token_result(
        payment_method_token_response,
        &mut router_data,
        is_retry_payment,
        should_continue_further,
    );
    let should_continue = match router_data
        .create_order_at_connector(state, &connector, should_continue_further, &gateway_context)
        .await?
    {
        Some(create_order_response) => {
            if let Ok(order_id) = create_order_response.clone().create_order_result {
                payment_data.set_connector_response_reference_id(Some(order_id))
            }

            // Set the response in routerdata response to carry forward
            router_data
                .update_router_data_with_create_order_response(create_order_response.clone());
            create_order_response.create_order_result.ok().map(|_| ())
        }
        // If create order is not required, then we can proceed with further processing
        None => Some(()),
    };

    // In case of authorize flow, pre-task and post-tasks are being called in build request
    // if we do not want to proceed further, then the function will return Ok(None, false)
    let (connector_request, should_continue_further) = match should_continue {
        Some(_) => {
            router_data
                .build_flow_specific_connector_request(
                    state,
                    &connector,
                    call_connector_action.clone(),
                )
                .await?
        }
        None => (None, false),
    };

    Ok(ConnectorServiceIntermediateState {
        router_data,
        connector_request,
        should_continue_further,
        gateway_context,
    })
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn complete_connector_service<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    processor: &domain::Processor,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    business_profile: &domain::Profile,
    return_raw_connector_response: Option<bool>,
    connector: &api::ConnectorData,
    call_connector_action: CallConnectorAction,
    merchant_connector_account_type_details: domain::MerchantConnectorAccountTypeDetails,
    req_state: ReqState,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    call_connector_service_response: ConnectorServiceIntermediateState<F, RouterDReq>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<(
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    domain::MerchantConnectorAccountTypeDetails,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector: services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>
        + Send
        + Sync,
{
    // Update payment trackers
    let (_, new_payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            state,
            req_state,
            processor,
            payment_data.clone(),
            frm_suggestion,
            header_payload.clone(),
            dimensions,
        )
        .await?;
    *payment_data = new_payment_data;

    let mut router_data = call_connector_service_response.router_data;
    let gateway_context = call_connector_service_response.gateway_context;
    let router_data = if call_connector_service_response.should_continue_further {
        // The status of payment_attempt and intent will be updated in the previous step
        // update this in router_data.
        // This is added because few connector integrations do not update the status,
        // and rely on previous status set in router_data
        // TODO: status is already set when constructing payment data, why should this be done again?
        // router_data.status = payment_data.get_payment_attempt().status;
        router_data
            .decide_flows(
                state,
                connector,
                call_connector_action,
                call_connector_service_response.connector_request,
                business_profile,
                header_payload.clone(),
                return_raw_connector_response,
                gateway_context.clone(),
            )
            .await
    } else {
        Ok(router_data)
    }?;

    let should_continue_payment = router_data.response.is_ok();

    // Call push notification step after the authorize/setup mandate flow completes
    let (router_data, should_continue_trigger) = if should_continue_payment {
        router_data
            .push_notification_step(state, connector, &gateway_context)
            .await?
    } else {
        (router_data, false)
    };

    // Call generate QR step after the authorize/setup mandate flow completes
    let (router_data, _should_continue_generate_qr) = if should_continue_payment {
        router_data
            .generate_qr_step(state, connector, &gateway_context)
            .await?
    } else {
        (router_data, false)
    };

    Ok((router_data, merchant_connector_account_type_details))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn call_connector_service_prerequisites<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    customer: &Option<domain::Customer>,
    call_connector_action: CallConnectorAction,
    schedule_time: Option<time::PrimitiveDateTime>,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    business_profile: &domain::Profile,
    is_retry_payment: bool,
    should_retry_with_pan: bool,
    all_keys_required: Option<bool>,
) -> RouterResult<(
    domain::MerchantConnectorAccountTypeDetails,
    Option<storage::CustomerUpdate>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    TokenizationAction,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let merchant_connector_account_type_details =
        domain::MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(Box::new(
            helpers::get_merchant_connector_account_v2(
                state,
                platform.get_processor(),
                connector.merchant_connector_id.as_ref(),
            )
            .await?,
        ));

    operation
        .to_domain()?
        .populate_payment_data(
            state,
            payment_data,
            platform.get_processor(),
            business_profile,
            &connector,
        )
        .await?;

    let updated_customer = call_create_connector_customer_if_required(
        state,
        customer,
        platform.get_processor(),
        &merchant_connector_account_type_details,
        payment_data,
        platform.get_initiator(),
    )
    .await?;

    let router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            customer,
            &merchant_connector_account_type_details,
            None,
            Some(header_payload),
        )
        .await?;

    let tokenization_action = operation
        .to_domain()?
        .get_connector_tokenization_action(state, payment_data)
        .await?;

    Ok((
        merchant_connector_account_type_details,
        updated_customer,
        router_data,
        tokenization_action,
    ))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
#[instrument(skip_all)]
pub async fn call_connector_service_prerequisites_for_external_vault_proxy<
    F,
    RouterDReq,
    ApiRequest,
    D,
>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    customer: &Option<domain::Customer>,
    call_connector_action: CallConnectorAction,
    schedule_time: Option<time::PrimitiveDateTime>,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    business_profile: &domain::Profile,
    is_retry_payment: bool,
    should_retry_with_pan: bool,
    all_keys_required: Option<bool>,
) -> RouterResult<(
    domain::MerchantConnectorAccountTypeDetails,
    domain::MerchantConnectorAccountTypeDetails,
    Option<storage::CustomerUpdate>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    // get merchant connector account related to external vault
    let external_vault_source: id_type::MerchantConnectorAccountId = business_profile
        .external_vault_connector_details
        .clone()
        .map(|connector_details| connector_details.vault_connector_id.clone())
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("mca_id not present for external vault")?;

    let external_vault_merchant_connector_account_type_details =
        domain::MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(Box::new(
            helpers::get_merchant_connector_account_v2(
                state,
                platform.get_processor(),
                Some(&external_vault_source),
            )
            .await?,
        ));

    let (
        merchant_connector_account_type_details,
        updated_customer,
        router_data,
        _tokenization_action,
    ) = call_connector_service_prerequisites(
        state,
        req_state,
        platform,
        connector,
        operation,
        payment_data,
        customer,
        call_connector_action,
        schedule_time,
        header_payload,
        frm_suggestion,
        business_profile,
        is_retry_payment,
        should_retry_with_pan,
        all_keys_required,
    )
    .await?;
    Ok((
        merchant_connector_account_type_details,
        external_vault_merchant_connector_account_type_details,
        updated_customer,
        router_data,
    ))
}

#[cfg(feature = "v2")]
#[instrument(skip_all)]
pub async fn internal_call_connector_service_prerequisites<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    business_profile: &domain::Profile,
) -> RouterResult<(
    domain::MerchantConnectorAccountTypeDetails,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let merchant_connector_details =
        payment_data
            .get_merchant_connector_details()
            .ok_or_else(|| {
                error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Merchant connector details not found in payment data")
            })?;
    let merchant_connector_account =
        domain::MerchantConnectorAccountTypeDetails::MerchantConnectorDetails(
            merchant_connector_details,
        );

    operation
        .to_domain()?
        .populate_payment_data(
            state,
            payment_data,
            platform.get_processor(),
            business_profile,
            &connector,
        )
        .await?;

    let router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            &None,
            &merchant_connector_account,
            None,
            None,
        )
        .await?;

    Ok((merchant_connector_account, router_data))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn connector_service_decider<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    business_profile: &domain::Profile,
    return_raw_connector_response: Option<bool>,
    merchant_connector_account_type_details: domain::MerchantConnectorAccountTypeDetails,
    guest_customer: Option<hyperswitch_domain_models::payments::GuestCustomer>,
) -> RouterResult<RouterData<F, RouterDReq, router_types::PaymentsResponseData>>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let mut router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            &None,
            &merchant_connector_account_type_details,
            None,
            Some(header_payload.clone()),
        )
        .await?;

    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    payment_data.add_guest_customer(&mut router_data, &guest_customer)?;

    // Extract previous gateway from payment data
    let previous_gateway = extract_gateway_system_from_payment_intent(payment_data);

    // do order creation
    let (execution_path, updated_state, rollout_result) = should_call_unified_connector_service(
        state,
        platform.get_processor(),
        &router_data,
        previous_gateway,
        call_connector_action.clone(),
        None,
        common_enums::TransactionType::Payment,
    )
    .await?;

    let lineage_ids = grpc_client::LineageIds::new(
        business_profile.merchant_id.clone(),
        business_profile.get_id().clone(),
    );

    let execution_mode = match execution_path {
        ExecutionPath::UnifiedConnectorService => ExecutionMode::Primary,
        ExecutionPath::ShadowUnifiedConnectorService => ExecutionMode::Shadow,
        // ExecutionMode is irrelevant for Direct path in this context
        ExecutionPath::Direct => ExecutionMode::NotApplicable,
    };

    let gateway_context = gateway_context::RouterGatewayContext {
        creds_identifier: payment_data.get_creds_identifier().map(|id| id.to_string()),
        processor: platform.get_processor().clone(),
        header_payload: header_payload.clone(),
        lineage_ids,
        merchant_connector_account: merchant_connector_account_type_details.clone(),
        execution_path,
        kill_switch_enabled: rollout_result.kill_switch_enabled,
        kill_switch_threshold: rollout_result.kill_switch_threshold,
        connector_decline_threshold: rollout_result.connector_decline_threshold,
        rollout_scope: rollout_result.rollout_scope.clone(),
        execution_mode,
    };

    let should_continue = match router_data
        .create_order_at_connector(state, &connector, true, &gateway_context)
        .await?
    {
        Some(create_order_response) => {
            if let Ok(order_id) = create_order_response.clone().create_order_result {
                payment_data.set_connector_response_reference_id(Some(order_id))
            }

            // Set the response in routerdata response to carry forward
            router_data
                .update_router_data_with_create_order_response(create_order_response.clone());
            create_order_response.create_order_result.is_ok()
        }
        // If create order is not required, then we can proceed with further processing
        None => true,
    };

    let dimensions = Dimensions::new()
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_profile_id(business_profile.get_id().clone());
    (_, *payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            state,
            req_state,
            platform.get_processor(),
            payment_data.clone(),
            None, // frm_suggestion is not used in internal flows
            header_payload.clone(),
            &dimensions.without_profile_id(),
        )
        .await?;

    if should_continue {
        // The status of payment_attempt and intent will be updated in the previous step
        // update this in router_data.
        // This is added because few connector integrations do not update the status,
        // and rely on previous status set in router_data
        router_data.status = payment_data.get_payment_attempt().status;
        router_data
            .decide_flows(
                state,
                &connector,
                call_connector_action,
                None,
                business_profile,
                header_payload.clone(),
                return_raw_connector_response,
                gateway_context,
            )
            .await
    } else {
        Ok(router_data)
    }
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn decide_unified_connector_service_call<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    processor: &domain::Processor,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    call_connector_action: CallConnectorAction,
    schedule_time: Option<time::PrimitiveDateTime>,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    business_profile: &domain::Profile,
    is_retry_payment: bool,
    should_retry_with_pan: bool,
    return_raw_connector_response: Option<bool>,
    merchant_connector_account_type_details: domain::MerchantConnectorAccountTypeDetails,
    mut router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    tokenization_action: TokenizationAction,
) -> RouterResult<(
    ConnectorServiceIntermediateState<F, RouterDReq>,
    SessionState,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    record_time_taken_with(|| async {
        // Extract previous gateway from payment data
        let previous_gateway = extract_gateway_system_from_payment_intent(payment_data);

        let (execution_path, updated_state, rollout_result) =
            should_call_unified_connector_service(
                state,
                processor,
                &router_data,
                previous_gateway,
                call_connector_action.clone(),
                None,
                common_enums::TransactionType::Payment,
            )
            .await?;
        let lineage_ids = grpc_client::LineageIds::new(
            business_profile.merchant_id.clone(),
            business_profile.get_id().clone(),
        );

        let execution_mode = match execution_path {
            ExecutionPath::UnifiedConnectorService => ExecutionMode::Primary,
            ExecutionPath::ShadowUnifiedConnectorService => ExecutionMode::Shadow,
            // ExecutionMode is irrelevant for Direct path in this context
            ExecutionPath::Direct => ExecutionMode::NotApplicable,
        };

        let gateway_context = gateway_context::RouterGatewayContext {
            creds_identifier: payment_data.get_creds_identifier().map(|id| id.to_string()),
            processor: processor.clone(),
            header_payload: header_payload.clone(),
            lineage_ids,
            merchant_connector_account: merchant_connector_account_type_details.clone(),
            execution_path,
            kill_switch_enabled: rollout_result.kill_switch_enabled,
            kill_switch_threshold: rollout_result.kill_switch_threshold,
            connector_decline_threshold: rollout_result.connector_decline_threshold,
            rollout_scope: rollout_result.rollout_scope.clone(),
            execution_mode,
        };

        let call_connector_service_response = call_connector_service(
            &updated_state,
            req_state,
            processor,
            connector,
            operation,
            payment_data,
            call_connector_action,
            schedule_time,
            header_payload,
            frm_suggestion,
            business_profile,
            is_retry_payment,
            should_retry_with_pan,
            return_raw_connector_response,
            merchant_connector_account_type_details,
            router_data,
            tokenization_action,
            gateway_context,
        )
        .await?;

        Ok((call_connector_service_response, updated_state))
    })
    .await
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn call_unified_connector_service_for_external_proxy<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    processor: &domain::Processor,
    connector: &api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    call_connector_action: &CallConnectorAction,
    header_payload: HeaderPayload,
    frm_suggestion: Option<storage_enums::FrmSuggestion>,
    business_profile: &domain::Profile,
    merchant_connector_account_type_details: domain::MerchantConnectorAccountTypeDetails,
    external_vault_merchant_connector_account_type_details: domain::MerchantConnectorAccountTypeDetails,
    mut router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<RouterData<F, RouterDReq, router_types::PaymentsResponseData>>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    record_time_taken_with(|| async {
        // No rollout gate runs on the external-vault proxy path, so there is no gate result
        // to carry.
        let gateway_context = gateway_context::RouterGatewayContext::from_rollout(
            processor.clone(),
            header_payload.clone(),
            grpc_client::LineageIds::new(
                business_profile.merchant_id.clone(),
                business_profile.get_id().clone(),
            ),
            merchant_connector_account_type_details.clone(),
            payment_data.get_creds_identifier().map(|id| id.to_string()),
            ExecutionPath::UnifiedConnectorService,
            helpers::RolloutExecutionResult::default(),
        );

        let add_access_token_result = router_data
            .add_access_token(
                state,
                connector,
                processor,
                payment_data.get_creds_identifier(),
                &gateway_context,
            )
            .await?;
        let should_continue_further = access_token::update_router_data_with_access_token_result(
            &add_access_token_result,
            &mut router_data,
            call_connector_action,
        );

        (_, *payment_data) = operation
            .to_update_tracker()?
            .update_trackers(
                state,
                req_state,
                processor,
                payment_data.clone(),
                frm_suggestion,
                header_payload.clone(),
                dimensions,
            )
            .await?;

        if should_continue_further {
            router_data
                .call_unified_connector_service_with_external_vault_proxy(
                    state,
                    &header_payload,
                    gateway_context.lineage_ids.clone(),
                    merchant_connector_account_type_details.clone(),
                    external_vault_merchant_connector_account_type_details.clone(),
                    processor,
                    gateway_context.rollout_settings(),
                )
                .await?;
        }

        Ok(router_data)
    })
    .await
}

#[cfg(feature = "v1")]
// This function does not perform the tokenization action, as the payment method is not saved in this flow.
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn proxy_for_call_connector_service<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    call_connector_action: CallConnectorAction,
    validate_result: &operations::ValidateResult,
    schedule_time: Option<time::PrimitiveDateTime>,
    header_payload: HeaderPayload,

    business_profile: &domain::Profile,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<(
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    helpers::MerchantConnectorAccountType,
)>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    let stime_connector = Instant::now();

    let merchant_connector_account = construct_profile_id_and_get_mca(
        state,
        platform.get_processor(),
        payment_data,
        &connector.connector_name.to_string(),
        connector.merchant_connector_id.as_ref(),
        false,
    )
    .await?;

    if payment_data
        .get_payment_attempt()
        .merchant_connector_id
        .is_none()
    {
        payment_data.set_merchant_connector_id_in_attempt(merchant_connector_account.get_mca_id());
    }

    if payment_data
        .get_payment_attempt()
        .account_information
        .as_ref()
        .is_none_or(|information| information.connector_label.is_none())
    {
        payment_data.set_account_information_in_attempt(Some(
            MerchantConnectorAccountInformation {
                connector_label: merchant_connector_account.get_connector_label(),
            },
        ));
    }

    let merchant_recipient_data = None;

    let mut router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            business_profile,
            &merchant_connector_account,
            merchant_recipient_data,
            Some(header_payload.clone()),
            payment_data.get_payment_attempt().payment_method,
            payment_data.get_payment_attempt().payment_method_type,
        )
        .await?;

    let (execution_path, updated_state, rollout_result) = should_call_unified_connector_service(
        state,
        platform.get_processor(),
        &router_data,
        None,
        call_connector_action.clone(),
        None,
        common_enums::TransactionType::Payment,
    )
    .await?;

    let lineage_ids = grpc_client::LineageIds::new(
        business_profile.merchant_id.clone(),
        business_profile.get_id().clone(),
    );

    let execution_mode = match execution_path {
        ExecutionPath::UnifiedConnectorService => ExecutionMode::Primary,
        ExecutionPath::ShadowUnifiedConnectorService => ExecutionMode::Shadow,
        // ExecutionMode is irrelevant for Direct path in this context
        ExecutionPath::Direct => ExecutionMode::NotApplicable,
    };

    let gateway_context = gateway_context::RouterGatewayContext {
        creds_identifier: payment_data.get_creds_identifier().map(|id| id.to_string()),
        processor: platform.get_processor().clone(),
        header_payload: header_payload.clone(),
        lineage_ids,
        merchant_connector_account: merchant_connector_account.clone(),
        execution_path,
        kill_switch_enabled: rollout_result.kill_switch_enabled,
        kill_switch_threshold: rollout_result.kill_switch_threshold,
        connector_decline_threshold: rollout_result.connector_decline_threshold,
        rollout_scope: rollout_result.rollout_scope.clone(),
        execution_mode,
    };

    // Update feature metadata to track Direct routing usage for stickiness
    update_gateway_system_in_feature_metadata(payment_data, gateway_context.get_gateway_system())?;

    let add_access_token_result = router_data
        .add_access_token(
            &updated_state,
            &connector,
            platform.get_processor(),
            payment_data.get_creds_identifier(),
            &gateway_context,
        )
        .await?;

    router_data
        .add_session_token(&updated_state, &connector, &gateway_context)
        .await?;

    let should_continue_further = access_token::update_router_data_with_access_token_result(
        &add_access_token_result,
        &mut router_data,
        &call_connector_action,
    );

    if let Ok(router_types::PaymentsResponseData::PreProcessingResponse {
        session_token: Some(session_token),
        ..
    }) = router_data.response.to_owned()
    {
        payment_data.push_sessions_token(session_token);
    };

    let (connector_request, should_continue_further) = if should_continue_further {
        if gateway_context.execution_path.is_direct_gateway() {
            router_data
                .build_flow_specific_connector_request(
                    &updated_state,
                    &connector,
                    call_connector_action.clone(),
                )
                .await?
        } else {
            (None, should_continue_further)
        }
    } else {
        (None, false)
    };

    if should_add_task_to_process_tracker(payment_data) {
        operation
            .to_domain()?
            .add_task_to_process_tracker(
                &updated_state,
                payment_data.get_payment_attempt(),
                validate_result.requeue,
                schedule_time,
            )
            .await
            .map_err(|error| logger::error!(process_tracker_error=?error))
            .ok();
    }

    let frm_suggestion = None;
    (_, *payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            &updated_state,
            req_state,
            platform.get_processor(),
            payment_data.clone(),
            frm_suggestion,
            header_payload.clone(),
            &dimensions,
        )
        .await?;

    let router_data = if should_continue_further {
        // The status of payment_attempt and intent will be updated in the previous step
        // update this in router_data.
        // This is added because few connector integrations do not update the status,
        // and rely on previous status set in router_data
        router_data.status = payment_data.get_payment_attempt().status;
        router_data
            .decide_flows(
                &updated_state,
                &connector,
                call_connector_action,
                connector_request,
                business_profile,
                header_payload.clone(),
                return_raw_connector_response,
                gateway_context,
            )
            .await
    } else {
        Ok(router_data)
    }?;

    let etime_connector = Instant::now();
    let duration_connector = etime_connector.saturating_duration_since(stime_connector);
    tracing::info!(duration = format!("Duration taken: {}", duration_connector.as_millis()));

    Ok((router_data, merchant_connector_account))
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all)]
pub async fn proxy_for_call_connector_service<F, RouterDReq, ApiRequest, D>(
    state: &SessionState,
    req_state: ReqState,
    platform: &domain::Platform,
    connector: api::ConnectorData,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    call_connector_action: CallConnectorAction,
    header_payload: HeaderPayload,
    business_profile: &domain::Profile,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<RouterData<F, RouterDReq, router_types::PaymentsResponseData>>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let stime_connector = Instant::now();

    let merchant_connector_account =
        domain::MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(Box::new(
            helpers::get_merchant_connector_account_v2(
                state,
                platform.get_processor(),
                connector.merchant_connector_id.as_ref(),
            )
            .await?,
        ));
    let dimensions = Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());

    operation
        .to_domain()?
        .populate_payment_data(
            state,
            payment_data,
            platform.get_processor(),
            business_profile,
            &connector,
        )
        .await?;

    let mut router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            platform.get_processor(),
            &None,
            &merchant_connector_account,
            None,
            Some(header_payload.clone()),
        )
        .await?;

    // Every recovery attempt is routed from the rollout config alone; the gateway is not sticky
    // across attempts, so there is no previous gateway to consider.
    let (execution_path, updated_state, rollout_result) = should_call_unified_connector_service(
        state,
        platform.get_processor(),
        &router_data,
        None,
        call_connector_action.clone(),
        None,
        common_enums::TransactionType::Payment,
    )
    .await?;

    let lineage_ids = grpc_client::LineageIds::new(
        business_profile.merchant_id.clone(),
        business_profile.get_id().clone(),
    );

    let gateway_context = gateway_context::RouterGatewayContext::from_rollout(
        platform.get_processor().clone(),
        header_payload.clone(),
        lineage_ids,
        merchant_connector_account.clone(),
        payment_data.get_creds_identifier().map(|id| id.to_string()),
        execution_path,
        rollout_result,
    );

    let add_access_token_result = router_data
        .add_access_token(
            &updated_state,
            &connector,
            platform.get_processor(),
            payment_data.get_creds_identifier(),
            &gateway_context,
        )
        .await?;

    let mut should_continue_further = access_token::update_router_data_with_access_token_result(
        &add_access_token_result,
        &mut router_data,
        &call_connector_action,
    );

    router_data
        .add_session_token(&updated_state, &connector, &gateway_context)
        .await?;

    let (connector_request, should_continue_further) = if should_continue_further {
        if gateway_context.execution_path.is_direct_gateway() {
            router_data
                .build_flow_specific_connector_request(
                    &updated_state,
                    &connector,
                    call_connector_action.clone(),
                )
                .await?
        } else {
            (None, should_continue_further)
        }
    } else {
        (None, false)
    };

    (_, *payment_data) = operation
        .to_update_tracker()?
        .update_trackers(
            &updated_state,
            req_state,
            platform.get_processor(),
            payment_data.clone(),
            None,
            header_payload.clone(),
            &dimensions,
        )
        .await?;

    let router_data = if should_continue_further {
        router_data
            .decide_flows(
                &updated_state,
                &connector,
                call_connector_action,
                connector_request,
                business_profile,
                header_payload.clone(),
                return_raw_connector_response,
                gateway_context,
            )
            .await
    } else {
        Ok(router_data)
    }?;

    let etime_connector = Instant::now();
    let duration_connector = etime_connector.saturating_duration_since(stime_connector);
    tracing::info!(duration = format!("Duration taken: {}", duration_connector.as_millis()));

    Ok(router_data)
}

struct ApplePayWallet;
struct PazeWallet;
struct GooglePayWallet;

#[async_trait::async_trait]
pub trait WalletFlow<F, D>: Send + Sync
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    /// Check if wallet data is already decrypted and return token if so
    fn check_predecrypted_token(
        &self,
        _payment_data: &D,
        _merchant_connector_account: &helpers::MerchantConnectorAccountType,
    ) -> CustomResult<Option<PaymentMethodToken>, errors::ApiErrorResponse> {
        // Default implementation returns None (no pre-decrypted data)
        Ok(None)
    }

    async fn decide_wallet_flow(
        &self,
        state: &SessionState,
        payment_data: &D,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
        business_profile: &domain::Profile,
        processor: &domain::Processor,
    ) -> CustomResult<Option<DecideWalletFlow>, errors::ApiErrorResponse>;

    async fn decrypt_wallet_token(
        &self,
        wallet_flow: &DecideWalletFlow,
        payment_data: &D,
    ) -> CustomResult<PaymentMethodToken, errors::ApiErrorResponse>;
}

#[async_trait::async_trait]
impl<F, D> WalletFlow<F, D> for PazeWallet
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    async fn decide_wallet_flow(
        &self,
        state: &SessionState,
        _payment_data: &D,
        _merchant_connector_account: &helpers::MerchantConnectorAccountType,
        _business_profile: &domain::Profile,
        _processor: &domain::Processor,
    ) -> CustomResult<Option<DecideWalletFlow>, errors::ApiErrorResponse> {
        let paze_keys = state
            .conf
            .paze_decrypt_keys
            .as_ref()
            .get_required_value("Paze decrypt keys")
            .attach_printable("Paze decrypt keys not found in the configuration")?;

        let wallet_flow = DecideWalletFlow::PazeDecrypt(PazePaymentProcessingDetails {
            paze_private_key: paze_keys.get_inner().paze_private_key.clone(),
            paze_private_key_passphrase: paze_keys.get_inner().paze_private_key_passphrase.clone(),
        });
        Ok(Some(wallet_flow))
    }

    async fn decrypt_wallet_token(
        &self,
        wallet_flow: &DecideWalletFlow,
        payment_data: &D,
    ) -> CustomResult<PaymentMethodToken, errors::ApiErrorResponse> {
        let paze_payment_processing_details = wallet_flow
            .get_paze_payment_processing_details()
            .get_required_value("Paze payment processing details")
            .attach_printable(
                "Paze payment processing details not found in Paze decryption flow",
            )?;

        let paze_wallet_data = payment_data
                .get_payment_method_data()
                .and_then(|payment_method_data| payment_method_data.get_wallet_data())
                .and_then(|wallet_data| wallet_data.get_paze_wallet_data())
                .get_required_value("Paze wallet token").attach_printable(
                    "Paze wallet data not found in the payment method data during the Paze decryption flow",
                )?;

        let paze_data = decrypt_paze_token(
            paze_wallet_data.clone(),
            paze_payment_processing_details.paze_private_key.clone(),
            paze_payment_processing_details
                .paze_private_key_passphrase
                .clone(),
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("failed to decrypt paze token")?;

        let paze_decrypted_data = paze_data
            .parse_value::<hyperswitch_domain_models::router_data::PazeDecryptedData>(
                "PazeDecryptedData",
            )
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("failed to parse PazeDecryptedData")?;
        Ok(PaymentMethodToken::PazeDecrypt(Box::new(
            paze_decrypted_data,
        )))
    }
}

#[async_trait::async_trait]
impl<F, D> WalletFlow<F, D> for ApplePayWallet
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    fn check_predecrypted_token(
        &self,
        payment_data: &D,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
    ) -> CustomResult<Option<PaymentMethodToken>, errors::ApiErrorResponse> {
        let apple_pay_wallet_data = payment_data
            .get_payment_method_data()
            .and_then(|payment_method_data| payment_method_data.get_wallet_data())
            .and_then(|wallet_data| wallet_data.get_apple_pay_wallet_data());

        if let Some(data) = apple_pay_wallet_data {
            match &data.payment_data {
                common_payments_types::ApplePayPaymentData::Encrypted(_) => Ok(None),
                common_payments_types::ApplePayPaymentData::Decrypted(
                    apple_pay_predecrypt_data,
                ) => {
                    helpers::validate_card_expiry(
                        &apple_pay_predecrypt_data.application_expiration_month,
                        &apple_pay_predecrypt_data.application_expiration_year,
                    )?;

                    if is_applepay_predecrypted_flow_supported(
                        merchant_connector_account.get_metadata(),
                    ) {
                        Ok(Some(PaymentMethodToken::ApplePayDecrypt(Box::new(
                            apple_pay_predecrypt_data.clone(),
                        ))))
                    } else {
                        Err(errors::ApiErrorResponse::PreconditionFailed {
                            message: "Predecrypted token is not enabled for ApplePay.".to_string(),
                        }
                        .into())
                    }
                }
            }
        } else {
            Ok(None)
        }
    }

    async fn decide_wallet_flow(
        &self,
        state: &SessionState,
        payment_data: &D,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
        business_profile: &domain::Profile,
        processor: &domain::Processor,
    ) -> CustomResult<Option<DecideWalletFlow>, errors::ApiErrorResponse> {
        let apple_pay_metadata = check_apple_pay_metadata(
            state,
            Some(merchant_connector_account),
            business_profile,
            processor,
        )
        .await;

        add_apple_pay_flow_metrics(
            &apple_pay_metadata,
            payment_data.get_payment_attempt().connector.clone(),
            payment_data.get_payment_attempt().merchant_id.clone(),
        );

        let wallet_flow = match apple_pay_metadata {
            Some(domain::ApplePayFlow::DecryptAtApplication(payment_processing_details)) => Some(
                DecideWalletFlow::ApplePayDecrypt(payment_processing_details),
            ),
            Some(domain::ApplePayFlow::SkipDecryption) | None => None,
        };
        Ok(wallet_flow)
    }

    async fn decrypt_wallet_token(
        &self,
        wallet_flow: &DecideWalletFlow,
        payment_data: &D,
    ) -> CustomResult<PaymentMethodToken, errors::ApiErrorResponse> {
        let apple_pay_payment_processing_details = wallet_flow
            .get_apple_pay_payment_processing_details()
            .get_required_value("Apple Pay payment processing details")
            .attach_printable(
                "Apple Pay payment processing details not found in Apple Pay decryption flow",
            )?;
        let apple_pay_wallet_data = payment_data
                .get_payment_method_data()
                .and_then(|payment_method_data| payment_method_data.get_wallet_data())
                .and_then(|wallet_data| wallet_data.get_apple_pay_wallet_data())
                .get_required_value("Apple Pay wallet token").attach_printable(
                    "Apple Pay wallet data not found in the payment method data during the Apple Pay decryption flow",
                )?;

        let apple_pay_predecrypt = decrypt_apple_pay_wallet_data(
            apple_pay_payment_processing_details,
            apple_pay_wallet_data,
        )
        .await?;

        Ok(PaymentMethodToken::ApplePayDecrypt(Box::new(
            apple_pay_predecrypt,
        )))
    }
}

#[async_trait::async_trait]
impl<F, D> WalletFlow<F, D> for GooglePayWallet
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    fn check_predecrypted_token(
        &self,
        payment_data: &D,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
    ) -> CustomResult<Option<PaymentMethodToken>, errors::ApiErrorResponse> {
        let google_pay_wallet_data = payment_data
            .get_payment_method_data()
            .and_then(|payment_method_data| payment_method_data.get_wallet_data())
            .and_then(|wallet_data| wallet_data.get_google_pay_wallet_data());

        if let Some(data) = google_pay_wallet_data {
            match &data.tokenization_data {
                common_payments_types::GpayTokenizationData::Encrypted(_) => Ok(None),
                common_payments_types::GpayTokenizationData::Decrypted(
                    google_pay_predecrypt_data,
                ) => {
                    if is_googlepay_predecrypted_flow_supported(
                        merchant_connector_account.get_metadata(),
                    ) {
                        helpers::validate_card_expiry(
                            &google_pay_predecrypt_data.card_exp_month,
                            &google_pay_predecrypt_data.card_exp_year,
                        )?;
                        Ok(Some(PaymentMethodToken::GooglePayDecrypt(Box::new(
                            google_pay_predecrypt_data.clone(),
                        ))))
                    } else {
                        Err(errors::ApiErrorResponse::PreconditionFailed {
                            message: "Predecrypted token flow is not enabled for GooglePay."
                                .to_string(),
                        }
                        .into())
                    }
                }
            }
        } else {
            Ok(None)
        }
    }
    async fn decide_wallet_flow(
        &self,
        state: &SessionState,
        _payment_data: &D,
        merchant_connector_account: &helpers::MerchantConnectorAccountType,
        _business_profile: &domain::Profile,
        _processor: &domain::Processor,
    ) -> CustomResult<Option<DecideWalletFlow>, errors::ApiErrorResponse> {
        Ok(
            get_google_pay_connector_wallet_details(state, merchant_connector_account)
                .map(DecideWalletFlow::GooglePayDecrypt),
        )
    }

    async fn decrypt_wallet_token(
        &self,
        wallet_flow: &DecideWalletFlow,
        payment_data: &D,
    ) -> CustomResult<PaymentMethodToken, errors::ApiErrorResponse> {
        let google_pay_payment_processing_details = wallet_flow
            .get_google_pay_payment_processing_details()
            .get_required_value("Google Pay payment processing details")
            .attach_printable(
                "Google Pay payment processing details not found in Google Pay decryption flow",
            )?;

        let google_pay_wallet_data = payment_data
                .get_payment_method_data()
                .and_then(|payment_method_data| payment_method_data.get_wallet_data())
                .and_then(|wallet_data| wallet_data.get_google_pay_wallet_data())
                .get_required_value("Paze wallet token").attach_printable(
                    "Google Pay wallet data not found in the payment method data during the Google Pay decryption flow",
                )?;

        let google_pay_data = decrypt_google_pay_wallet_data(
            google_pay_payment_processing_details,
            google_pay_wallet_data,
        )
        .await?;
        Ok(PaymentMethodToken::GooglePayDecrypt(Box::new(
            google_pay_data,
        )))
    }
}

/// Shared by the confirm flow (`WalletFlow::decrypt_wallet_token`) and the eligibility check.
async fn decrypt_apple_pay_wallet_data(
    payment_processing_details: &payments_api::PaymentProcessingDetails,
    apple_pay_wallet_data: &domain::ApplePayWalletData,
) -> CustomResult<common_types::payments::ApplePayPredecryptData, errors::ApiErrorResponse> {
    let apple_pay_data =
        ApplePayData::token_json(domain::WalletData::ApplePay(apple_pay_wallet_data.clone()))
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("failed to parse apple pay token to json")?;
    decrypt_apple_pay_data(payment_processing_details, &apple_pay_data).await
}

async fn decrypt_apple_pay_data(
    payment_processing_details: &payments_api::PaymentProcessingDetails,
    apple_pay_data: &ApplePayData,
) -> CustomResult<common_types::payments::ApplePayPredecryptData, errors::ApiErrorResponse> {
    let apple_pay_data = apple_pay_data
        .decrypt(
            &payment_processing_details.payment_processing_certificate,
            &payment_processing_details.payment_processing_certificate_key,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("failed to decrypt apple pay token")?;

    let apple_pay_predecrypt_internal = apple_pay_data
        .parse_value::<hyperswitch_domain_models::router_data::ApplePayPredecryptDataInternal>(
            "ApplePayPredecryptDataInternal",
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable(
            "failed to parse decrypted apple pay response to ApplePayPredecryptData",
        )?;

    common_types::payments::ApplePayPredecryptData::try_from(apple_pay_predecrypt_internal)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable(
            "failed to convert ApplePayPredecryptDataInternal to ApplePayPredecryptData",
        )
}

/// Decrypt using a linked certificate cache, independently of connector accounts.
#[cfg(feature = "v2")]
pub(crate) async fn decrypt_apple_pay_resource(
    resource_data: &serde_json::Value,
    resource_key: &Secret<serde_json::Value>,
    payment_data: &Secret<String>,
) -> RouterResult<common_types::payments::ApplePayPredecryptData> {
    let details = apple_pay_processing_details_from_resource(resource_data, resource_key)
        .ok_or(errors::ApiErrorResponse::InvalidRequestData {
            message: "The linked Apple Pay resource has no certificate or private key".to_string(),
        })
        .attach_printable(
            "Failed to extract Apple Pay processing details from the linked resource",
        )?;
    let apple_pay_data = ApplePayData::from_encoded_token(payment_data)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("failed to parse apple pay token to json")?;
    decrypt_apple_pay_data(&details, &apple_pay_data).await
}

fn apple_pay_processing_details_from_resource(
    resource_data: &serde_json::Value,
    resource_key: &Secret<serde_json::Value>,
) -> Option<payments_api::PaymentProcessingDetails> {
    let certificate = resource_data
        .get("data")?
        .get("payment_processing_certificate")?
        .as_str()?;
    let certificate_key = resource_key
        .peek()
        .get("data")?
        .get("payment_processing_certificate_key")?
        .as_str()?;
    Some(payments_api::PaymentProcessingDetails {
        payment_processing_certificate: Secret::new(certificate.to_owned()),
        payment_processing_certificate_key: Secret::new(certificate_key.to_owned()),
    })
}

/// Shared by the confirm flow (`WalletFlow::decrypt_wallet_token`) and the eligibility check.
async fn decrypt_google_pay_wallet_data(
    payment_processing_details: &GooglePayPaymentProcessingDetails,
    google_pay_wallet_data: &domain::GooglePayWalletData,
) -> CustomResult<common_types::payments::GPayPredecryptData, errors::ApiErrorResponse> {
    let decryptor = helpers::GooglePayTokenDecryptor::new(
        payment_processing_details
            .google_pay_root_signing_keys
            .clone(),
        payment_processing_details.google_pay_recipient_id.clone(),
        payment_processing_details.google_pay_private_key.clone(),
        // INTERNAL_GATEWAY additionally enforces that the decrypted token's
        // gatewayMerchantId matches the merchant being paid. Signature verification stays
        // off, and DIRECT recipients are merchant supplied and left unverified, as today.
        payment_processing_details.google_pay_tokenization_type,
        payment_processing_details
            .google_pay_gateway_merchant_id
            .clone(),
    )
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("failed to create google pay token decryptor")?;

    let google_pay_token = google_pay_wallet_data
        .tokenization_data
        .get_encrypted_google_pay_token()
        .change_context(errors::ApiErrorResponse::InternalServerError)?
        .clone();

    // should_verify_token is set to false to disable verification of token
    let google_pay_data_internal = decryptor
        .decrypt_token(google_pay_token, false)
        .map_err(|error| {
            logger::warn!(?error, "failed to decrypt google pay token");
            let api_error = match error.current_context() {
                // The gateway merchant id carried by the token does not match the gateway
                // merchant id configured for the merchant (or is missing from either side).
                // Authorization was never attempted with the connector; this is a gateway
                // configuration mismatch, so report it as an invalid request instead of a
                // connector authorization failure.
                errors::GooglePayDecryptionError::InvalidGatewayMerchantId => {
                    errors::ApiErrorResponse::InvalidRequestData {
                        message: "Failed to decrypt the Google Pay token: gateway merchant id \
                                  in the token does not match the gateway merchant id \
                                  configured for the merchant"
                            .to_string(),
                    }
                }

                // Everything else, including a recipient that does not match the configured
                // gateway, is our own fault and stays a server error as it is today.
                _ => errors::ApiErrorResponse::InternalServerError,
            };
            error.change_context(api_error)
        })
        .attach_printable("failed to decrypt google pay token")?;
    Ok(common_types::payments::GPayPredecryptData::from(
        google_pay_data_internal,
    ))
}

#[derive(Debug, Clone)]
pub enum DecideWalletFlow {
    ApplePayDecrypt(payments_api::PaymentProcessingDetails),
    PazeDecrypt(PazePaymentProcessingDetails),
    GooglePayDecrypt(GooglePayPaymentProcessingDetails),
    SkipDecryption,
}

impl DecideWalletFlow {
    fn get_paze_payment_processing_details(&self) -> Option<&PazePaymentProcessingDetails> {
        if let Self::PazeDecrypt(details) = self {
            Some(details)
        } else {
            None
        }
    }

    fn get_apple_pay_payment_processing_details(
        &self,
    ) -> Option<&payments_api::PaymentProcessingDetails> {
        if let Self::ApplePayDecrypt(details) = self {
            Some(details)
        } else {
            None
        }
    }

    fn get_google_pay_payment_processing_details(
        &self,
    ) -> Option<&GooglePayPaymentProcessingDetails> {
        if let Self::GooglePayDecrypt(details) = self {
            Some(details)
        } else {
            None
        }
    }
}

pub async fn get_merchant_bank_data_for_open_banking_connectors(
    merchant_connector_account: &helpers::MerchantConnectorAccountType,
    processor: &domain::Processor,
    connector: &api::ConnectorData,
    state: &SessionState,
) -> RouterResult<Option<router_types::MerchantRecipientData>> {
    let merchant_data = merchant_connector_account
        .get_additional_merchant_data()
        .get_required_value("additional_merchant_data")?
        .into_inner()
        .peek()
        .clone();

    let merchant_recipient_data = merchant_data
        .parse_value::<router_types::AdditionalMerchantData>("AdditionalMerchantData")
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("failed to decode MerchantRecipientData")?;

    let connector_name = enums::Connector::to_string(&connector.connector_name);
    let locker_based_connector_list = state.conf.locker_based_open_banking_connectors.clone();
    let contains = locker_based_connector_list
        .connector_list
        .contains(connector_name.as_str());

    let recipient_id = helpers::get_recipient_id_for_open_banking(&merchant_recipient_data)?;
    let final_recipient_data = if let Some(id) = recipient_id {
        if contains {
            // Customer Id for OpenBanking connectors will be merchant_id as the account data stored at locker belongs to the merchant
            let merchant_id_str = processor
                .get_account()
                .get_id()
                .get_string_repr()
                .to_owned();
            let cust_id = id_type::CustomerId::try_from(std::borrow::Cow::from(merchant_id_str))
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to convert to CustomerId")?;
            let locker_resp = cards::get_encrypted_data_from_vault(
                state,
                processor.get_key_store(),
                &cust_id,
                processor.get_account().get_id(),
                id.as_str(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Merchant bank account data could not be fetched from locker")?;

            let parsed: router_types::MerchantAccountData = locker_resp
                .peek()
                .to_string()
                .parse_struct("MerchantAccountData")
                .change_context(errors::ApiErrorResponse::InternalServerError)?;

            Some(router_types::MerchantRecipientData::AccountData(parsed))
        } else {
            Some(router_types::MerchantRecipientData::ConnectorRecipientId(
                Secret::new(id),
            ))
        }
    } else {
        None
    };
    Ok(final_recipient_data)
}

#[cfg(feature = "v1")]
async fn blocklist_guard<F, ApiRequest, D>(
    state: &SessionState,
    processor: &domain::Processor,
    dimensions: &DimensionsWithProcessorAndProviderMerchantId,
    operation: &BoxedOperation<'_, F, ApiRequest, D>,
    payment_data: &mut D,
    business_profile: &domain::Profile,
) -> CustomResult<bool, errors::ApiErrorResponse>
where
    F: Send + Clone + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let blocklist_guard_enabled = dimensions
        .with_profile_id(business_profile.get_id().clone())
        .get_payment_blocklist_guard(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;

    if blocklist_guard_enabled {
        Ok(operation
            .to_domain()?
            .guard_payment_against_blocklist(
                state,
                processor,
                dimensions,
                payment_data,
                business_profile,
            )
            .await?)
    } else {
        operation
            .to_domain()?
            .populate_payment_fingerprint(state, processor, payment_data)
            .await;
        Ok(false)
    }
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn call_multiple_connectors_service<F, Op, Req, D>(
    state: &SessionState,
    processor: &domain::Processor,
    connectors: api::SessionConnectorDatas,
    _operation: &Op,
    mut payment_data: D,
    customer: &Option<domain::Customer>,
    _session_surcharge_details: Option<api::SessionSurchargeDetails>,
    business_profile: &domain::Profile,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<D>
where
    Op: Debug,
    F: Send + Clone + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, Req, router_types::PaymentsResponseData>,
    RouterData<F, Req, router_types::PaymentsResponseData>: Feature<F, Req> + Send,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, Req, router_types::PaymentsResponseData>,
{
    let call_connectors_start_time = Instant::now();
    let mut join_handlers = Vec::with_capacity(connectors.len());
    for session_connector_data in connectors.iter() {
        let merchant_connector_account =
            domain::MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(Box::new(
                helpers::get_merchant_connector_account_v2(
                    state,
                    processor,
                    session_connector_data
                        .connector
                        .merchant_connector_id
                        .as_ref(),
                )
                .await?,
            ));

        let connector_id = session_connector_data.connector.connector.id();
        let router_data = payment_data
            .construct_router_data_with_callbacks(
                state,
                connector_id,
                processor,
                customer,
                &merchant_connector_account,
                None,
                Some(header_payload.clone()),
            )
            .await?;
        let gateway_context = gateway_context::RouterGatewayContext::direct(
            processor.clone(),
            merchant_connector_account.clone(),
            business_profile.merchant_id.clone(),
            business_profile.get_id().clone(),
            payment_data.get_creds_identifier().map(|id| id.to_string()),
        );

        let res = router_data.decide_flows(
            state,
            &session_connector_data.connector,
            CallConnectorAction::Trigger,
            None,
            business_profile,
            header_payload.clone(),
            return_raw_connector_response,
            gateway_context,
        );

        join_handlers.push(res);
    }

    let result = join_all(join_handlers).await;

    for (connector_res, session_connector) in result.into_iter().zip(connectors) {
        let connector_name = session_connector.connector.connector_name.to_string();
        match connector_res {
            Ok(connector_response) => {
                if let Ok(router_types::PaymentsResponseData::SessionResponse {
                    session_token,
                    ..
                }) = connector_response.response.clone()
                {
                    // If session token is NoSessionTokenReceived, it is not pushed into the sessions_token as there is no response or there can be some error
                    // In case of error, that error is already logged
                    if !matches!(
                        session_token,
                        api_models::payments::SessionToken::NoSessionTokenReceived,
                    ) {
                        payment_data.push_sessions_token(session_token);
                    }
                }
                if let Err(connector_error_response) = connector_response.response {
                    logger::error!(
                        "sessions_connector_error {} {:?}",
                        connector_name,
                        connector_error_response
                    );
                }
            }
            Err(api_error) => {
                logger::error!("sessions_api_error {} {:?}", connector_name, api_error);
            }
        }
    }

    let call_connectors_end_time = Instant::now();
    let call_connectors_duration =
        call_connectors_end_time.saturating_duration_since(call_connectors_start_time);
    tracing::info!(duration = format!("Duration taken: {}", call_connectors_duration.as_millis()));

    Ok(payment_data)
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn call_multiple_connectors_service<F, Op, Req, D>(
    state: &SessionState,
    processor: &domain::Processor,
    connectors: api::SessionConnectorDatas,
    _operation: &Op,
    mut payment_data: D,
    session_surcharge_details: Option<api::SessionSurchargeDetails>,
    business_profile: &domain::Profile,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
) -> RouterResult<D>
where
    Op: Debug,
    F: Send + Clone + Sync,
    Req: Send + Sync + Clone,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, Req, router_types::PaymentsResponseData>,
    RouterData<F, Req, router_types::PaymentsResponseData>: Feature<F, Req>,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, Req, router_types::PaymentsResponseData>,
{
    let call_connectors_start_time = Instant::now();
    let mut join_handlers = Vec::with_capacity(connectors.len());
    for session_connector_data in connectors.iter() {
        let connector_id = session_connector_data.connector.connector.id();

        let merchant_connector_account = construct_profile_id_and_get_mca(
            state,
            processor,
            &payment_data,
            &session_connector_data.connector.connector_name.to_string(),
            session_connector_data
                .connector
                .merchant_connector_id
                .as_ref(),
            false,
        )
        .await?;

        payment_data.set_surcharge_details(session_surcharge_details.as_ref().and_then(
            |session_surcharge_details| {
                session_surcharge_details.fetch_surcharge_details(
                    session_connector_data.payment_method_sub_type.into(),
                    session_connector_data.payment_method_sub_type,
                    None,
                )
            },
        ));

        let router_data = payment_data
            .construct_router_data_with_callbacks(
                state,
                connector_id,
                processor,
                business_profile,
                &merchant_connector_account,
                None,
                Some(header_payload.clone()),
                Some(session_connector_data.payment_method_type),
                Some(session_connector_data.payment_method_sub_type),
            )
            .await?;

        let res = decide_unified_connector_service_call_for_multiple_connectors_service(
            state,
            &session_connector_data.connector,
            processor,
            CallConnectorAction::Trigger,
            business_profile,
            header_payload.clone(),
            return_raw_connector_response,
            merchant_connector_account.clone(),
            router_data,
            payment_data.get_creds_identifier().map(|id| id.to_string()),
        );

        join_handlers.push(res);
    }

    let result = join_all(join_handlers).await;

    for (connector_res, session_connector) in result.into_iter().zip(connectors) {
        let connector_name = session_connector.connector.connector_name.to_string();
        match connector_res {
            Ok(connector_response) => {
                if let Ok(router_types::PaymentsResponseData::SessionResponse {
                    session_token,
                    ..
                }) = connector_response.response.clone()
                {
                    // If session token is NoSessionTokenReceived, it is not pushed into the sessions_token as there is no response or there can be some error
                    // In case of error, that error is already logged
                    if !matches!(
                        session_token,
                        api_models::payments::SessionToken::NoSessionTokenReceived,
                    ) {
                        payment_data.push_sessions_token(session_token);
                    }
                }
                if let Err(connector_error_response) = connector_response.response {
                    logger::error!(
                        "sessions_connector_error {} {:?}",
                        connector_name,
                        connector_error_response
                    );
                }
            }
            Err(api_error) => {
                logger::error!("sessions_api_error {} {:?}", connector_name, api_error);
            }
        }
    }

    // If click_to_pay is enabled and authentication_product_ids is configured in profile, we need to attach click_to_pay block in the session response for invoking click_to_pay SDK
    if business_profile.is_click_to_pay_enabled {
        if let Some(value) = business_profile.authentication_product_ids.clone() {
            let session_token = get_session_token_for_click_to_pay(
                state,
                processor,
                value,
                payment_data.get_payment_intent(),
                business_profile.get_id(),
            )
            .await?;
            payment_data.push_sessions_token(session_token);
        }
    }

    let call_connectors_end_time = Instant::now();
    let call_connectors_duration =
        call_connectors_end_time.saturating_duration_since(call_connectors_start_time);
    tracing::info!(duration = format!("Duration taken: {}", call_connectors_duration.as_millis()));

    Ok(payment_data)
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn decide_unified_connector_service_call_for_multiple_connectors_service<F, RouterDReq>(
    state: &SessionState,
    connector: &api::ConnectorData,
    processor: &domain::Processor,
    call_connector_action: CallConnectorAction,
    business_profile: &domain::Profile,
    header_payload: HeaderPayload,
    return_raw_connector_response: Option<bool>,
    merchant_connector_account: helpers::MerchantConnectorAccountType,
    router_data: RouterData<F, RouterDReq, router_types::PaymentsResponseData>,
    creds_identifier: Option<String>,
) -> RouterResult<RouterData<F, RouterDReq, router_types::PaymentsResponseData>>
where
    F: Send + Clone + Sync,
    RouterData<F, RouterDReq, router_types::PaymentsResponseData>:
        Feature<F, RouterDReq> + Send + Clone,
    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
{
    let (execution_path, updated_state, rollout_result) = should_call_unified_connector_service(
        state,
        processor,
        &router_data,
        None, // No previous gateway information required for session flow
        call_connector_action.clone(),
        None,
        common_enums::TransactionType::Payment,
    )
    .await?;

    let lineage_ids = grpc_client::LineageIds::new(
        business_profile.merchant_id.clone(),
        business_profile.get_id().clone(),
    );

    let execution_mode = match execution_path {
        ExecutionPath::UnifiedConnectorService => ExecutionMode::Primary,
        ExecutionPath::ShadowUnifiedConnectorService => ExecutionMode::Shadow,
        // ExecutionMode is irrelevant for Direct path in this context
        ExecutionPath::Direct => ExecutionMode::NotApplicable,
    };

    let gateway_context = gateway_context::RouterGatewayContext {
        creds_identifier,
        processor: processor.clone(),
        header_payload: header_payload.clone(),
        lineage_ids,
        merchant_connector_account: merchant_connector_account.clone(),
        execution_path,
        kill_switch_enabled: rollout_result.kill_switch_enabled,
        kill_switch_threshold: rollout_result.kill_switch_threshold,
        connector_decline_threshold: rollout_result.connector_decline_threshold,
        rollout_scope: rollout_result.rollout_scope.clone(),
        execution_mode,
    };

    router_data
        .decide_flows(
            &updated_state,
            connector,
            call_connector_action,
            None,
            business_profile,
            header_payload.clone(),
            return_raw_connector_response,
            gateway_context,
        )
        .await
}

#[cfg(feature = "v1")]
pub async fn get_session_token_for_click_to_pay(
    state: &SessionState,
    processor: &domain::Processor,
    authentication_product_ids: common_types::payments::AuthenticationConnectorAccountMap,
    payment_intent: &payments::PaymentIntent,
    profile_id: &id_type::ProfileId,
) -> RouterResult<api_models::payments::SessionToken> {
    let click_to_pay_mca_id = authentication_product_ids
        .get_click_to_pay_connector_account_id()
        .change_context(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "authentication_product_ids".into(),
        })?;
    let merchant_connector_account = state
        .accounts_store
        .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
            processor.get_account().get_id(),
            &click_to_pay_mca_id,
            processor.get_key_store(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
            id: click_to_pay_mca_id.get_string_repr().to_string(),
        })?;
    let click_to_pay_metadata: ClickToPayMetaData = merchant_connector_account
        .metadata
        .parse_value("ClickToPayMetaData")
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error while parsing ClickToPayMetaData")?;
    let transaction_currency = payment_intent
        .currency
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("currency is not present in payment_data.payment_intent")?;
    let required_amount_type = common_utils::types::StringMajorUnitForConnector;
    let transaction_amount = required_amount_type
        .convert(payment_intent.amount, transaction_currency)
        .change_context(errors::ApiErrorResponse::AmountConversionFailed {
            amount_type: "string major unit",
        })?;

    let customer_details_value = payment_intent
        .customer_details
        .clone()
        .get_required_value("customer_details")?;

    let customer_details: CustomerData = customer_details_value
        .parse_value("CustomerData")
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error while parsing customer data from payment intent")?;

    validate_customer_details_for_click_to_pay(&customer_details)?;

    let provider = match merchant_connector_account.connector_name.as_str() {
        "ctp_mastercard" => Some(enums::CtpServiceProvider::Mastercard),
        "ctp_visa" => Some(enums::CtpServiceProvider::Visa),
        _ => None,
    };

    let card_brands =
        get_card_brands_based_on_active_merchant_connector_account(state, profile_id, processor)
            .await?;

    Ok(api_models::payments::SessionToken::ClickToPay(Box::new(
        api_models::payments::ClickToPaySessionResponse {
            dpa_id: click_to_pay_metadata.dpa_id,
            dpa_name: click_to_pay_metadata.dpa_name,
            locale: click_to_pay_metadata.locale,
            card_brands,
            acquirer_bin: click_to_pay_metadata.acquirer_bin,
            acquirer_merchant_id: click_to_pay_metadata.acquirer_merchant_id,
            merchant_category_code: click_to_pay_metadata.merchant_category_code,
            merchant_country_code: click_to_pay_metadata.merchant_country_code,
            transaction_amount,
            transaction_currency_code: transaction_currency,
            phone_number: customer_details.phone.clone(),
            email: customer_details.email.clone(),
            phone_country_code: customer_details.phone_country_code.clone(),
            provider,
            dpa_client_id: click_to_pay_metadata.dpa_client_id.clone(),
        },
    )))
}

#[cfg(feature = "v1")]
async fn get_card_brands_based_on_active_merchant_connector_account(
    state: &SessionState,
    profile_id: &id_type::ProfileId,
    processor: &domain::Processor,
) -> RouterResult<HashSet<enums::CardNetwork>> {
    let merchant_configured_payment_connectors = state
        .accounts_store
        .list_enabled_connector_accounts_by_profile_id(
            profile_id,
            processor.get_key_store(),
            common_enums::ConnectorType::PaymentProcessor,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error when fetching merchant connector accounts")?;

    let payment_connectors_eligible_for_click_to_pay =
        state.conf.authentication_providers.click_to_pay.clone();

    let filtered_payment_connector_accounts: Vec<
        hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount,
    > = merchant_configured_payment_connectors
        .into_iter()
        .filter(|account| {
            enums::Connector::from_str(&account.connector_name)
                .ok()
                .map(|connector| payment_connectors_eligible_for_click_to_pay.contains(&connector))
                .unwrap_or(false)
        })
        .collect();

    let mut card_brands = HashSet::new();

    for account in filtered_payment_connector_accounts {
        if let Some(values) = &account.payment_methods_enabled {
            for val in values {
                let payment_methods_enabled: api_models::admin::PaymentMethodsEnabled =
                    serde_json::from_value(val.peek().to_owned()).inspect_err(|err| {
                        logger::error!("Failed to parse Payment methods enabled data set from dashboard because {}", err)
                    })
                    .change_context(errors::ApiErrorResponse::InternalServerError)?;
                if let Some(payment_method_types) = payment_methods_enabled.payment_method_types {
                    for payment_method_type in payment_method_types {
                        if let Some(networks) = payment_method_type.card_networks {
                            card_brands.extend(networks);
                        }
                    }
                }
            }
        }
    }
    Ok(card_brands)
}

pub fn validate_customer_details_for_click_to_pay(
    customer_details: &CustomerData,
) -> RouterResult<()> {
    match (
        customer_details.phone.as_ref(),
        customer_details.phone_country_code.as_ref(),
        customer_details.email.as_ref()
    ) {
        (None, None, Some(_)) => Ok(()),
        (Some(_), Some(_), Some(_)) => Ok(()),
        (Some(_), Some(_), None) => Ok(()),
        (Some(_), None, Some(_)) => Ok(()),
        (None, Some(_), None) => Err(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "phone".into(),
        })
        .attach_printable("phone number is not present in payment_intent.customer_details"),
        (Some(_), None, None) => Err(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "phone_country_code".into(),
        })
        .attach_printable("phone_country_code is not present in payment_intent.customer_details"),
        (_, _, _) => Err(errors::ApiErrorResponse::MissingRequiredFields {
            field_names: vec!["phone".into(), "phone_country_code".into(), "email".into()],
        })
        .attach_printable("either of phone, phone_country_code or email is not present in payment_intent.customer_details"),
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn call_create_connector_customer_if_required<F, Req, D>(
    state: &SessionState,
    connector_customer_map: Option<&pii::SecretSerdeValue>,
    processor: &domain::Processor,
    initiator: Option<&domain::Initiator>,
    business_profile: &domain::Profile,
    merchant_connector_account: &helpers::MerchantConnectorAccountType,
    payment_data: &mut D,
    access_token: Option<&AccessToken>,
    gateway_context: &gateway::context::RouterGatewayContext,
) -> RouterResult<Option<storage::CustomerUpdate>>
where
    F: Send + Clone + Sync,
    Req: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, Req, router_types::PaymentsResponseData>,
    RouterData<F, Req, router_types::PaymentsResponseData>: Feature<F, Req> + Send,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, Req, router_types::PaymentsResponseData>,
{
    let connector_name = merchant_connector_account.get_connector_name();

    match connector_name {
        Some(connector_name) => {
            let connector = api::ConnectorData::get_connector_by_name(
                &state.conf.connectors,
                &connector_name,
                api::GetToken::Connector,
                merchant_connector_account.get_mca_id(),
            )?;

            let label = {
                let connector_label = core_utils::get_connector_label(
                    payment_data.get_payment_intent().business_country,
                    payment_data.get_payment_intent().business_label.as_ref(),
                    payment_data
                        .get_payment_attempt()
                        .business_sub_label
                        .as_ref(),
                    &connector_name,
                );

                if let Some(connector_label) = merchant_connector_account
                    .get_mca_id()
                    .map(|mca_id| mca_id.get_string_repr().to_string())
                    .or(connector_label)
                {
                    connector_label
                } else {
                    let profile_id = payment_data
                        .get_payment_intent()
                        .profile_id
                        .as_ref()
                        .get_required_value("profile_id")
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("profile_id is not set in payment_intent")?;

                    format!("{connector_name}_{}", profile_id.get_string_repr())
                }
            };

            match customers::should_call_connector_create_customer(
                &connector,
                connector_customer_map,
                payment_data.get_payment_attempt(),
                &label,
            ) {
                customers::ConnectorCustomerAction::CreateCustomer => {
                    // Create customer at connector and update the customer table to store this data
                    let mut customer_router_data = payment_data
                        .construct_router_data_with_callbacks(
                            state,
                            connector.connector.id(),
                            processor,
                            business_profile,
                            merchant_connector_account,
                            None,
                            None,
                            payment_data.get_payment_attempt().payment_method,
                            payment_data.get_payment_attempt().payment_method_type,
                        )
                        .await?;

                    customer_router_data.access_token = access_token.cloned();

                    let connector_customer_id = customer_router_data
                        .create_connector_customer(state, &connector, gateway_context)
                        .await?;

                    let customer_update: Option<
                        hyperswitch_domain_models::customer::CustomerUpdate,
                    > = customers::update_connector_customer_in_customers(
                        &label,
                        connector_customer_map,
                        connector_customer_id.clone(),
                        initiator,
                    )
                    .await;

                    payment_data.set_connector_customer_id(connector_customer_id);
                    Ok(customer_update)
                }
                customers::ConnectorCustomerAction::StoreGeneratedCustomerId(
                    generated_customer_id,
                ) => {
                    // Only update with generated customer ID if there's no existing connector customer
                    let customer_update: Option<
                        hyperswitch_domain_models::customer::CustomerUpdate,
                    > = customers::update_connector_customer_in_customers(
                        &label,
                        connector_customer_map,
                        Some(generated_customer_id.clone()),
                        initiator,
                    )
                    .await;

                    payment_data.set_connector_customer_id(Some(generated_customer_id));
                    Ok(customer_update)
                }
                customers::ConnectorCustomerAction::UseExistingCustomer(
                    existing_connector_customer_id,
                ) => {
                    // Customer already created in previous calls use the same value, no need to update
                    payment_data.set_connector_customer_id(
                        existing_connector_customer_id.map(ToOwned::to_owned),
                    );
                    Ok(None)
                }
            }
        }
        None => Ok(None),
    }
}

#[cfg(feature = "v2")]
pub async fn call_create_connector_customer_if_required<F, Req, D>(
    state: &SessionState,
    customer: &Option<domain::Customer>,
    processor: &domain::Processor,
    merchant_connector_account: &domain::MerchantConnectorAccountTypeDetails,
    payment_data: &mut D,
    initiator: Option<&domain::Initiator>,
) -> RouterResult<Option<storage::CustomerUpdate>>
where
    F: Send + Clone + Sync,
    Req: Send + Sync,

    // To create connector flow specific interface data
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
    D: ConstructFlowSpecificData<F, Req, router_types::PaymentsResponseData>,
    RouterData<F, Req, router_types::PaymentsResponseData>: Feature<F, Req> + Send,

    // To construct connector flow specific api
    dyn api::Connector:
        services::api::ConnectorIntegration<F, Req, router_types::PaymentsResponseData>,
{
    let connector_name = payment_data.get_payment_attempt().connector.clone();

    let profile_id = payment_data.get_payment_intent().profile_id.clone();
    let default_gateway_context = gateway_context::RouterGatewayContext::direct(
        processor.clone(),
        merchant_connector_account.clone(),
        payment_data.get_payment_intent().merchant_id.clone(),
        profile_id,
        payment_data.get_creds_identifier().map(|id| id.to_string()),
    );
    match connector_name {
        Some(connector_name) => {
            let connector = api::ConnectorData::get_connector_by_name(
                &state.conf.connectors,
                &connector_name,
                api::GetToken::Connector,
                merchant_connector_account.get_id(),
            )?;

            let (should_call_connector, existing_connector_customer_id) =
                customers::should_call_connector_create_customer(
                    &connector,
                    customer,
                    merchant_connector_account,
                );

            if should_call_connector {
                // Create customer at connector and update the customer table to store this data
                let router_data = payment_data
                    .construct_router_data_with_callbacks(
                        state,
                        connector.connector.id(),
                        processor,
                        customer,
                        merchant_connector_account,
                        None,
                        None,
                    )
                    .await?;

                let connector_customer_id = router_data
                    .create_connector_customer(state, &connector, &default_gateway_context)
                    .await?;

                let customer_update = customers::update_connector_customer_in_customers(
                    merchant_connector_account,
                    customer.as_ref(),
                    connector_customer_id.clone(),
                    initiator,
                )
                .await;

                payment_data.set_connector_customer_id(connector_customer_id);
                Ok(customer_update)
            } else {
                // Customer already created in previous calls use the same value, no need to update
                payment_data.set_connector_customer_id(
                    existing_connector_customer_id.map(ToOwned::to_owned),
                );
                Ok(None)
            }
        }
        None => Ok(None),
    }
}

#[cfg(feature = "v1")]
async fn complete_confirmation_for_click_to_pay_if_required<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    payment_data: &D,
) -> RouterResult<()>
where
    F: Send + Clone + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let payment_attempt = payment_data.get_payment_attempt();
    let payment_intent = payment_data.get_payment_intent();
    let service_details = payment_data.get_click_to_pay_service_details();
    let authentication = payment_data.get_authentication();

    let should_do_uas_confirmation_call = service_details
        .as_ref()
        .map(|details| details.is_network_confirmation_call_required())
        .unwrap_or(false);
    if should_do_uas_confirmation_call
        && (payment_intent.status == storage_enums::IntentStatus::Succeeded
            || payment_intent.status == storage_enums::IntentStatus::Failed)
    {
        let authentication_connector_id = authentication
            .as_ref()
            .and_then(|auth| auth.authentication.merchant_connector_id.clone())
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "Failed to get authentication connector id from authentication table",
            )?;
        let key_store = processor.get_key_store();
        let merchant_id = processor.get_processor_merchant_id();

        let connector_mca = state
            .accounts_store
            .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                &merchant_id,
                &authentication_connector_id,
                key_store,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                id: authentication_connector_id.get_string_repr().to_string(),
            })?;

        let payment_method = payment_attempt
            .payment_method
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get payment method from payment attempt")?;

        ClickToPay::confirmation(
            state,
            payment_attempt.authentication_id.as_ref(),
            payment_intent.currency,
            payment_attempt.status,
            service_details.cloned(),
            &helpers::MerchantConnectorAccountType::DbVal(Box::new(connector_mca.clone())),
            &connector_mca.connector_name,
            payment_method,
            payment_attempt.net_amount.get_order_amount(),
            Some(&payment_intent.payment_id),
            &merchant_id,
        )
        .await?;
        Ok(())
    } else {
        Ok(())
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
async fn complete_postprocessing_steps_if_required<F, Q, RouterDReq, D>(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    merchant_conn_account: &helpers::MerchantConnectorAccountType,
    connector: &api::ConnectorData,
    payment_data: &mut D,
    _operation: &BoxedOperation<'_, F, Q, D>,
    header_payload: Option<HeaderPayload>,
) -> RouterResult<()>
where
    F: Send + Clone + Sync,
    RouterDReq: Send + Sync,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,

    RouterData<F, RouterDReq, router_types::PaymentsResponseData>: Feature<F, RouterDReq> + Send,
    dyn api::Connector:
        services::api::ConnectorIntegration<F, RouterDReq, router_types::PaymentsResponseData>,
    D: ConstructFlowSpecificData<F, RouterDReq, router_types::PaymentsResponseData>,
{
    if connector.connector_name != router_types::Connector::Plaid
        || !matches!(
            payment_data.get_payment_method_data(),
            Some(domain::PaymentMethodData::OpenBanking(
                domain::OpenBankingData::OpenBankingPIS { .. }
            ))
        )
    {
        return Ok(());
    }

    let router_data = payment_data
        .construct_router_data_with_callbacks(
            state,
            connector.connector.id(),
            processor,
            business_profile,
            merchant_conn_account,
            None,
            header_payload,
            payment_data.get_payment_attempt().payment_method,
            payment_data.get_payment_attempt().payment_method_type,
        )
        .await?;

    let result = router_data.postprocessing_steps(state, connector).await?;
    if let Ok(router_types::PaymentsResponseData::PostProcessingResponse {
        session_token: Some(token),
    }) = result.response
    {
        payment_data.push_sessions_token(api::SessionToken::OpenBanking(token));
    }
    Ok(())
}

pub fn is_preprocessing_required_for_wallets(connector_name: String) -> bool {
    connector_name == *"trustpay" || connector_name == *"payme"
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn construct_profile_id_and_get_mca<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    payment_data: &D,
    connector_name: &str,
    merchant_connector_id: Option<&id_type::MerchantConnectorAccountId>,
    _should_validate: bool,
) -> RouterResult<helpers::MerchantConnectorAccountType>
where
    F: Clone,
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    let profile_id = payment_data
        .get_payment_intent()
        .profile_id
        .as_ref()
        .get_required_value("profile_id")
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("profile_id is not set in payment_intent")?
        .clone();

    #[cfg(feature = "v2")]
    let profile_id = payment_data.get_payment_intent().profile_id.clone();

    let merchant_connector_account = helpers::get_merchant_connector_account(
        state,
        processor,
        payment_data.get_creds_identifier(),
        &profile_id,
        connector_name,
        merchant_connector_id,
    )
    .await?;

    Ok(merchant_connector_account)
}

#[cfg(feature = "v2")]
fn is_payment_method_tokenization_enabled_for_connector(
    state: &SessionState,
    connector_name: &str,
    payment_method: storage::enums::PaymentMethod,
    payment_method_type: Option<storage::enums::PaymentMethodType>,
    mandate_flow_enabled: storage_enums::FutureUsage,
    payment_method_token: Option<&PaymentMethodToken>,
) -> RouterResult<bool> {
    let connector_tokenization_filter = state.conf.tokenization.0.get(connector_name);

    Ok(connector_tokenization_filter
        .map(|connector_filter| {
            connector_filter
                .payment_method
                .clone()
                .contains(&payment_method)
                && is_payment_method_type_allowed_for_connector(
                    payment_method_type,
                    payment_method_token,
                    connector_filter,
                )
                && is_payment_flow_allowed_for_connector(
                    mandate_flow_enabled,
                    connector_filter.flow.clone(),
                )
        })
        .unwrap_or(false))
}
// Determines connector tokenization eligibility: if no flow restriction, allow for one-off/CIT with raw cards; if flow = “mandates”, only allow MIT off-session with stored tokens.
#[cfg(feature = "v2")]
fn is_payment_flow_allowed_for_connector(
    mandate_flow_enabled: storage_enums::FutureUsage,
    payment_flow: Option<PaymentFlow>,
) -> bool {
    if payment_flow.is_none() {
        true
    } else {
        matches!(payment_flow, Some(PaymentFlow::Mandates))
            && matches!(mandate_flow_enabled, storage_enums::FutureUsage::OffSession)
    }
}

#[cfg(feature = "v1")]
fn is_payment_method_tokenization_enabled_for_connector(
    state: &SessionState,
    connector_name: &str,
    payment_method: storage::enums::PaymentMethod,
    payment_method_type: Option<storage::enums::PaymentMethodType>,
    payment_method_token: Option<&PaymentMethodToken>,
    mandate_flow_enabled: Option<storage_enums::FutureUsage>,
    authentication_type: Option<common_enums::AuthenticationType>,
) -> RouterResult<bool> {
    let connector_tokenization_filter = state.conf.tokenization.0.get(connector_name);

    Ok(connector_tokenization_filter
        .map(|connector_filter| {
            connector_filter
                .payment_method
                .clone()
                .contains(&payment_method)
                && is_payment_method_type_allowed_for_connector(
                    payment_method_type,
                    payment_method_token,
                    connector_filter,
                )
                && is_payment_flow_allowed_for_connector(
                    mandate_flow_enabled,
                    connector_filter.flow.clone(),
                )
                && is_card_authentication_type_allowed_for_connector(
                    payment_method,
                    authentication_type,
                    connector_filter.allowed_card_authentication_type,
                )
        })
        .unwrap_or(false))
}

fn is_card_authentication_type_allowed_for_connector(
    payment_method: storage_enums::PaymentMethod,
    authentication_type: Option<common_enums::AuthenticationType>,
    allowed_authentication_type: Option<common_enums::AuthenticationType>,
) -> bool {
    if payment_method == storage_enums::PaymentMethod::Card {
        match (authentication_type, allowed_authentication_type) {
            (Some(auth_type), Some(allowed_type)) => auth_type == allowed_type,
            (Some(_), None) | (None, Some(_)) | (None, None) => true,
        }
    } else {
        // If non card payment method, always return true
        true
    }
}

#[cfg(feature = "v1")]
fn is_payment_flow_allowed_for_connector(
    mandate_flow_enabled: Option<storage_enums::FutureUsage>,
    payment_flow: Option<PaymentFlow>,
) -> bool {
    if payment_flow.is_none() {
        true
    } else {
        matches!(payment_flow, Some(PaymentFlow::Mandates))
            && matches!(
                mandate_flow_enabled,
                Some(storage_enums::FutureUsage::OffSession)
            )
    }
}

fn is_apple_pay_pre_decrypt_type_connector_tokenization(
    payment_method_type: Option<storage::enums::PaymentMethodType>,
    payment_method_token: Option<&PaymentMethodToken>,
    apple_pay_pre_decrypt_flow_filter: Option<ApplePayPreDecryptFlow>,
) -> Option<bool> {
    match (
        payment_method_type,
        payment_method_token,
        apple_pay_pre_decrypt_flow_filter,
    ) {
        (
            Some(storage::enums::PaymentMethodType::ApplePay),
            Some(PaymentMethodToken::ApplePayDecrypt(..)),
            Some(apple_pay_pre_decrypt_flow_filter),
        ) => Some(matches!(
            apple_pay_pre_decrypt_flow_filter,
            ApplePayPreDecryptFlow::ConnectorTokenization
        )),
        // not applicable
        _ => None,
    }
}

fn is_google_pay_pre_decrypt_type_connector_tokenization(
    payment_method_type: Option<storage::enums::PaymentMethodType>,
    payment_method_token: Option<&PaymentMethodToken>,
    google_pay_pre_decrypt_flow_filter: Option<GooglePayPreDecryptFlow>,
) -> Option<bool> {
    match (
        payment_method_type,
        payment_method_token,
        google_pay_pre_decrypt_flow_filter,
    ) {
        (
            Some(storage::enums::PaymentMethodType::GooglePay),
            Some(PaymentMethodToken::GooglePayDecrypt(..)),
            Some(google_pay_pre_decrypt_flow_filter),
        ) => Some(matches!(
            google_pay_pre_decrypt_flow_filter,
            GooglePayPreDecryptFlow::ConnectorTokenization
        )),
        // not applicable
        _ => None,
    }
}

/// Feature-related data used by connector-specific flows.
///
/// # 1. PayPal returning customer flow
///
/// For PayPal, a returning customer flow requires the PayPal vault customer id
/// (`customer.id`) that was returned when the initial Cardholder Initiated
/// Transaction (CIT) was created. That id is obtained from the PayPal access
/// token and persisted in the router database as part of the stored PayPal
/// payment method for the customer and the relevant Merchant Connector
/// Account (MCA).
///
/// This function:
/// - identifies the PayPal context from the provided `customer_id`,
///   `payment_method_type`, and `merchant_connector_account`,
/// - selects the latest **active** PayPal payment method for that customer
///   and connector/MCA combination (older entries are effectively
///   overridden when multiple CITs are created), and
/// - reads the persisted PayPal vault customer id from that payment method
///   and places it into `FeatureData` so it can be passed to the PayPal SDK
///   to initialize the returning-customer flow.
///
/// For non-PayPal or flows without a stored PayPal payment method, this
/// function returns `None`.
#[cfg(feature = "v1")]
async fn get_feature_data(
    customer_id: Option<id_type::CustomerId>,
    payment_method_type: Option<enums::PaymentMethodType>,
    merchant_connector_account: &helpers::MerchantConnectorAccountType,
    state: &SessionState,
    merchant_id: &id_type::MerchantId,
    key_store: &domain::MerchantKeyStore,
    storage_scheme: storage_enums::MerchantStorageScheme,
) -> Option<FeatureData> {
    match (customer_id, payment_method_type) {
        (Some(customer_id), Some(enums::PaymentMethodType::Paypal)) => {
            let mca_id = merchant_connector_account.get_mca_id();
            let payment_methods = state
                .store
                .find_payment_method_by_customer_id_merchant_id_status_pm_type(
                    key_store,
                    &customer_id,
                    merchant_id,
                    storage_enums::PaymentMethodStatus::Active,
                    enums::PaymentMethodType::Paypal,
                    None,
                    storage_scheme,
                )
                .await
                .inspect_err(|err| {
                    router_env::logger::error!(
                        error=?err,
                        "Failed to fetch payment methods for returning customer flow, proceeding without feature data"
                    );
                })
                .unwrap_or_default();

            // Helper closure to extract payment reference by MCA ID
            let get_payment_ref =
                |pm: &hyperswitch_domain_models::payment_methods::PaymentMethod| {
                    pm.get_common_mandate_reference()
                        .ok()
                        .and_then(|mandate_ref| mandate_ref.payments)
                        .and_then(|payments| {
                            mca_id.as_ref().and_then(|id| payments.get(id).cloned())
                        })
                };

            let paypal_payment_ref = payment_methods
                .iter()
                .map(|pm| get_payment_ref(pm).map(|payment_ref| (pm.created_at, payment_ref)))
                .max_by_key(|opt| opt.as_ref().map(|(created_at, _)| *created_at))
                .flatten()
                .map(|(_, pm_data)| pm_data);

            paypal_payment_ref.map(|payment_ref| {
                FeatureData::PaypalReturningCustomer(Box::new(
                    hyperswitch_domain_models::router_data::PaypalReturningCustomerData {
                        paypal_vault_customer_id: payment_ref
                            .connector_mandate_request_reference_id
                            .clone()
                            .map(Secret::new),
                    },
                ))
            })
        }
        _ => None,
    }
}

async fn decide_apple_pay_flow(
    state: &SessionState,
    payment_method_type: Option<enums::PaymentMethodType>,
    merchant_connector_account: Option<&helpers::MerchantConnectorAccountType>,
    business_profile: &domain::Profile,
    processor: &domain::Processor,
) -> Option<domain::ApplePayFlow> {
    match payment_method_type {
        Some(enums::PaymentMethodType::ApplePay) => {
            check_apple_pay_metadata(
                state,
                merchant_connector_account,
                business_profile,
                processor,
            )
            .await
        }
        _ => None,
    }
}

#[cfg(feature = "v1")]
struct ApplePayCertificateAccounts<'a> {
    processor: &'a domain::Processor,
    business_profile: Option<&'a domain::Profile>,
    merchant_connector_account: &'a helpers::MerchantConnectorAccountType,
}

#[cfg(feature = "v1")]
async fn resolve_managed_apple_pay_certificate(
    accounts: &ApplePayCertificateAccounts<'_>,
) -> Option<payments_api::PaymentProcessingDetails> {
    let (data, encrypted_data) = accounts
        .merchant_connector_account
        .get_apple_pay_certificate_cache()
        .or_else(|| {
            accounts.business_profile.and_then(|profile| {
                profile
                    .apple_pay_certificates
                    .clone()
                    .map(|data| (data, profile.apple_pay_certificates_encrypted.clone()))
            })
        })
        .or_else(|| {
            accounts
                .processor
                .get_account()
                .apple_pay_certificates
                .clone()
                .map(|data| {
                    (
                        data,
                        accounts
                            .processor
                            .get_account()
                            .apple_pay_certificates_encrypted
                            .clone(),
                    )
                })
        })?;

    let certificate_key_json: Secret<serde_json::Value> = encrypted_data?.into_inner();
    apple_pay_processing_details_from_resource(&data, &certificate_key_json)
}

async fn check_apple_pay_metadata(
    state: &SessionState,
    merchant_connector_account: Option<&helpers::MerchantConnectorAccountType>,
    _business_profile: &domain::Profile,
    _processor: &domain::Processor,
) -> Option<domain::ApplePayFlow> {
    let mca = merchant_connector_account?;

    #[cfg(feature = "v1")]
    let managed_certificate = resolve_managed_apple_pay_certificate(&ApplePayCertificateAccounts {
        processor: _processor,
        business_profile: Some(_business_profile),
        merchant_connector_account: mca,
    })
    .await
    .map(domain::ApplePayFlow::DecryptAtApplication);
    #[cfg(not(feature = "v1"))]
    let managed_certificate: Option<domain::ApplePayFlow> = None;

    match managed_certificate {
        Some(managed_certificate) => Some(managed_certificate),
        None => {
            let metadata = mca.get_metadata();
            metadata.and_then(|apple_pay_metadata| {
                let parsed_metadata = get_applepay_metadata(Some(apple_pay_metadata.clone()));

                parsed_metadata.ok().and_then(|metadata| match metadata {
                    api_models::payments::ApplepaySessionTokenMetadata::ApplePayCombined(
                        apple_pay_combined,
                    ) => match apple_pay_combined.get_combined_metadata_required() {
                        Ok(api_models::payments::ApplePayCombinedMetadata::Simplified {
                            ..
                        }) => Some(domain::ApplePayFlow::DecryptAtApplication(
                            payments_api::PaymentProcessingDetails {
                                payment_processing_certificate: state
                                    .conf
                                    .applepay_decrypt_keys
                                    .get_inner()
                                    .apple_pay_ppc
                                    .clone(),
                                payment_processing_certificate_key: state
                                    .conf
                                    .applepay_decrypt_keys
                                    .get_inner()
                                    .apple_pay_ppc_key
                                    .clone(),
                            },
                        )),
                        Ok(api_models::payments::ApplePayCombinedMetadata::Manual {
                            payment_request_data: _,
                            session_token_data,
                        }) => {
                            if let Some(manual_payment_processing_details_at) =
                                session_token_data.payment_processing_details_at
                            {
                                match manual_payment_processing_details_at {
                                    payments_api::PaymentProcessingDetailsAt::Hyperswitch(
                                        payment_processing_details,
                                    ) => Some(domain::ApplePayFlow::DecryptAtApplication(
                                        payment_processing_details,
                                    )),
                                    payments_api::PaymentProcessingDetailsAt::Connector => {
                                        Some(domain::ApplePayFlow::SkipDecryption)
                                    }
                                }
                            } else {
                                Some(domain::ApplePayFlow::SkipDecryption)
                            }
                        }
                        Err(_) => {
                            // In the case were only predecrypted token in enabled donot throw error , just skip decryption
                            if apple_pay_combined.is_predecrypted_token_supported() {
                                Some(domain::ApplePayFlow::SkipDecryption)
                            } else {
                                None
                            }
                        }
                    },
                    api_models::payments::ApplepaySessionTokenMetadata::ApplePay(_) => {
                        Some(domain::ApplePayFlow::SkipDecryption)
                    }
                })
            })
        }
    }
}

fn get_google_pay_connector_wallet_details(
    state: &SessionState,
    merchant_connector_account: &helpers::MerchantConnectorAccountType,
) -> Option<GooglePayPaymentProcessingDetails> {
    let google_pay_decrypt_keys = state
        .conf
        .google_pay_decrypt_keys
        .as_ref()
        .map(|google_pay_keys| google_pay_keys.get_inner());
    let google_pay_root_signing_keys = google_pay_decrypt_keys
        .map(|google_pay_keys| google_pay_keys.google_pay_root_signing_keys.clone());
    match merchant_connector_account.get_connector_wallets_details() {
        Some(wallet_details) => {
            let google_pay_wallet_details = wallet_details
                .parse_value::<api_models::payments::GooglePayWalletDetails>(
                    "GooglePayWalletDetails",
                )
                .map_err(|error| {
                    logger::warn!(?error, "Failed to Parse Value to GooglePayWalletDetails")
                });

            google_pay_wallet_details
                .ok().map(|details| details.google_pay)
                .and_then(
                    |google_pay_wallet_details| {
                        match google_pay_wallet_details.provider_details {
                            api_models::payments::GooglePayProviderDetails::GooglePayMerchantDetails(merchant_details) => {
                                let tokenization_specification = merchant_details.merchant_info.tokenization_specification;

                                match tokenization_specification.tokenization_type {
                                    // The merchant registered no key of its own: the token is
                                    // encrypted to Hyperswitch's gateway key, and the recipient is
                                    // derived from the same gateway id that was sent to Google in
                                    // the session response.
                                    api_models::payments::GooglePayTokenizationType::InternalGateway => {
                                        let google_pay_gateway_id = google_pay_decrypt_keys
                                            .and_then(|google_pay_keys| google_pay_keys.google_pay_gateway_id.clone());
                                        let google_pay_private_key = google_pay_decrypt_keys
                                            .and_then(|google_pay_keys| google_pay_keys.google_pay_private_key.clone());
                                        // The same merchant id that was sent to Google as
                                        // gateway_merchant_id when the sheet was raised.
                                        let google_pay_gateway_merchant_id = merchant_connector_account
                                            .get_merchant_id()
                                            .map(|merchant_id| merchant_id.get_string_repr().to_owned());

                                        match (google_pay_private_key, google_pay_root_signing_keys, google_pay_gateway_id) {
                                            (Some(google_pay_private_key), Some(google_pay_root_signing_keys), Some(google_pay_gateway_id)) => {
                                                Some(GooglePayPaymentProcessingDetails {
                                                    google_pay_private_key,
                                                    google_pay_root_signing_keys,
                                                    google_pay_recipient_id: Secret::new(format!(
                                                        "{}{}",
                                                        consts::GOOGLE_PAY_GATEWAY_RECIPIENT_PREFIX,
                                                        google_pay_gateway_id
                                                    )),
                                                    google_pay_tokenization_type: api_models::payments::GooglePayTokenizationType::InternalGateway,
                                                    google_pay_gateway_merchant_id,
                                                })
                                            }
                                            _ => {
                                                logger::warn!("One or more of the following fields are missing in google_pay_decrypt_keys for an INTERNAL_GATEWAY merchant: google_pay_private_key, google_pay_root_signing_keys, google_pay_gateway_id");
                                                None
                                            }
                                        }
                                    }
                                    // The connector decrypts the token, Hyperswitch never sees the card.
                                    api_models::payments::GooglePayTokenizationType::PaymentGateway => None,
                                    api_models::payments::GooglePayTokenizationType::Direct => {
                                        match (
                                            tokenization_specification.parameters.private_key,
                                            google_pay_root_signing_keys,
                                            tokenization_specification.parameters.recipient_id,
                                            ) {
                                                (Some(google_pay_private_key), Some(google_pay_root_signing_keys), Some(google_pay_recipient_id)) => {
                                                    Some(GooglePayPaymentProcessingDetails {
                                                        google_pay_private_key,
                                                        google_pay_root_signing_keys,
                                                        google_pay_recipient_id,
                                                        google_pay_tokenization_type: api_models::payments::GooglePayTokenizationType::Direct,
                                                        google_pay_gateway_merchant_id: None,
                                                    })
                                                }
                                                _ => {
                                                    logger::warn!("One or more of the following fields are missing in GooglePayMerchantDetails: google_pay_private_key, google_pay_root_signing_keys, google_pay_recipient_id");
                                                    None
                                                }
                                            }
                                    }
                                }
                            }
                        }
                    }
                )
        }
        None => None,
    }
}

fn is_payment_method_type_allowed_for_connector(
    current_pm_type: Option<storage::enums::PaymentMethodType>,
    payment_method_token: Option<&PaymentMethodToken>,
    connector_filter: &PaymentMethodTokenFilter,
) -> bool {
    if let Some(apple_pay_enabled) = is_apple_pay_pre_decrypt_type_connector_tokenization(
        current_pm_type,
        payment_method_token,
        connector_filter.apple_pay_pre_decrypt_flow.clone(),
    ) {
        return apple_pay_enabled;
    }
    if let Some(google_pay_enabled) = is_google_pay_pre_decrypt_type_connector_tokenization(
        current_pm_type,
        payment_method_token,
        connector_filter.google_pay_pre_decrypt_flow.clone(),
    ) {
        return google_pay_enabled;
    }
    let pm_type_filter = connector_filter.payment_method_type.clone();
    match (current_pm_type).zip(pm_type_filter) {
        Some((pm_type, type_filter)) => match type_filter {
            PaymentMethodTypeTokenFilter::AllAccepted => true,
            PaymentMethodTypeTokenFilter::EnableOnly(enabled) => enabled.contains(&pm_type),
            PaymentMethodTypeTokenFilter::DisableOnly(disabled) => !disabled.contains(&pm_type),
        },
        None => true, // Allow all types if payment_method_type is not present
    }
}

/// Fetches the `pay_via_single_use_token` config of the payment method type from the merchant connector account
#[cfg(feature = "v1")]
fn get_pay_via_single_use_token_from_mca(
    merchant_connector_account: &helpers::MerchantConnectorAccountType,
    payment_method: storage::enums::PaymentMethod,
    payment_method_type: Option<storage::enums::PaymentMethodType>,
) -> Option<common_types::payment_methods::PayViaSingleUseToken> {
    let payment_methods_enabled = match merchant_connector_account {
        helpers::MerchantConnectorAccountType::DbVal(merchant_connector_account) => {
            merchant_connector_account.payment_methods_enabled.as_ref()
        }
        helpers::MerchantConnectorAccountType::CacheVal(_) => None,
    };

    payment_methods_enabled.zip(payment_method_type).and_then(
        |(payment_methods_enabled, payment_method_type)| {
            payment_methods_enabled
                .iter()
                .filter_map(|payment_methods_enabled| {
                    payment_methods_enabled
                        .clone()
                        .parse_value::<api_models::admin::PaymentMethodsEnabled>(
                            "PaymentMethodsEnabled",
                        )
                        .inspect_err(|err| {
                            logger::error!(
                                "Unable to deserialize payment methods enabled: {:?}",
                                err
                            )
                        })
                        .ok()
                })
                .filter(|payment_methods_enabled| {
                    payment_methods_enabled.payment_method == payment_method
                })
                .flat_map(|payment_methods_enabled| {
                    payment_methods_enabled
                        .payment_method_types
                        .unwrap_or_default()
                })
                .find(|request_payment_method_type| {
                    request_payment_method_type.payment_method_type == payment_method_type
                })
                .and_then(|request_payment_method_type| {
                    request_payment_method_type.pay_via_single_use_token
                })
        },
    )
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
async fn decide_payment_method_tokenize_action(
    state: &SessionState,
    connector_name: &str,
    payment_method: storage::enums::PaymentMethod,
    payment_intent_data: payments::PaymentIntent,
    pm_parent_token: Option<&str>,
    is_connector_tokenization_enabled: bool,
    is_network_transaction_id_flow: bool,
) -> RouterResult<TokenizationAction> {
    let is_stripe_split_payment = matches!(
        payment_intent_data.split_payments,
        Some(common_types::payments::SplitPaymentsRequest::StripeSplitPayment(_))
    ) && connector_name
        == router_types::Connector::Stripe.to_string();

    if is_stripe_split_payment {
        match pm_parent_token {
            // If the payment method is not stored in the router and this is not a network tokenization flow,
            // there is no need to resolve the payment method data from the payment method ID.
            // In this case, only connector-side tokenization is required.
            None if !is_network_transaction_id_flow => Ok(TokenizationAction::TokenizeInConnector),
            None | Some(_) => Ok(TokenizationAction::TokenizeInConnectorAndRouter),
        }
    } else {
        match pm_parent_token {
            None => Ok(if is_connector_tokenization_enabled {
                TokenizationAction::TokenizeInConnectorAndRouter
            } else {
                TokenizationAction::TokenizeInRouter
            }),

            Some(token) => {
                let redis_conn = state
                    .store
                    .get_redis_conn()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to get redis connection")?;

                let key = format!(
                    "pm_token_{}_{}_{}",
                    token.to_owned(),
                    payment_method,
                    connector_name
                );

                let connector_token_option = redis_conn
                    .get_key::<Option<String>>(&key.into())
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to fetch the token from redis")?;

                match connector_token_option {
                    Some(connector_token) => {
                        Ok(TokenizationAction::ConnectorToken(connector_token))
                    }
                    None => Ok(if is_connector_tokenization_enabled {
                        TokenizationAction::TokenizeInConnectorAndRouter
                    } else {
                        TokenizationAction::TokenizeInRouter
                    }),
                }
            }
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct PazePaymentProcessingDetails {
    pub paze_private_key: Secret<String>,
    pub paze_private_key_passphrase: Secret<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GooglePayPaymentProcessingDetails {
    pub google_pay_private_key: Secret<String>,
    pub google_pay_root_signing_keys: Secret<String>,
    pub google_pay_recipient_id: Secret<String>,
    /// Tokenization type configured on the MCA. `INTERNAL_GATEWAY` additionally enforces that
    /// the decrypted token's `gatewayMerchantId` matches the merchant being paid; signature
    /// verification stays off, as it does for `DIRECT`, whose recipients are typed by the
    /// merchant and are therefore left unverified.
    pub google_pay_tokenization_type: api_models::payments::GooglePayTokenizationType,
    /// Hyperswitch merchant id sent to Google as `gateway_merchant_id`, checked against the
    /// decrypted token. Set for `INTERNAL_GATEWAY` only.
    pub google_pay_gateway_merchant_id: Option<String>,
}
#[cfg(feature = "v1")]
#[derive(Clone, Debug)]
pub enum TokenizationAction {
    TokenizeInRouter,
    TokenizeInConnector,
    TokenizeInConnectorAndRouter,
    ConnectorToken(String),
    SkipConnectorTokenization,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug)]
pub enum TokenizationAction {
    TokenizeInConnector,
    SkipConnectorTokenization,
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn get_connector_tokenization_action_when_confirm_true<F, Req, D>(
    state: &SessionState,
    operation: &BoxedOperation<'_, F, Req, D>,
    payment_data: &mut D,
    validate_result: &operations::ValidateResult,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    should_retry_with_pan: bool,
    feature_config: &core_utils::FeatureConfig,
    connector_data: &api::ConnectorData,
    merchant_connector_account: &helpers::MerchantConnectorAccountType,
    single_use_token_flow: Option<single_use_token::SingleUseTokenFlow>,
) -> RouterResult<(D, TokenizationAction)>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let connector = payment_data.get_payment_attempt().connector.to_owned();
    let should_use_modular_pm_path = payment_data.get_payment_method_info().is_some_and(|pm| {
        feature_config.should_use_modular_pm_path(
            Some(pm.version),
            pm.compatibility_updated_at,
            Some(pm.last_modified),
        )
    });

    let is_mandate = payment_data
        .get_mandate_id()
        .as_ref()
        .and_then(|inner| inner.mandate_reference_id.as_ref())
        .map(|mandate_reference| match mandate_reference {
            mandates::MandateReferenceId::ConnectorMandateId(_) => true,
            mandates::MandateReferenceId::NetworkMandateId(_)
            | mandates::MandateReferenceId::CardWithLimitedData(_)
            | mandates::MandateReferenceId::NetworkTokenWithNTI(_) => false,
        })
        .unwrap_or(false);

    let payment_data_and_tokenization_action = match connector {
        Some(_) if is_mandate => {
            if should_use_modular_pm_path {
                payment_data.set_payment_method_data(None);
            }
            (
                payment_data.to_owned(),
                TokenizationAction::SkipConnectorTokenization,
            )
        }
        Some(connector) if is_operation_confirm(&operation) => {
            let payment_method = payment_data
                .get_payment_attempt()
                .payment_method
                .get_required_value("payment_method")?;
            let payment_method_type = payment_data.get_payment_attempt().payment_method_type;

            let mandate_flow_enabled = payment_data
                .get_payment_attempt()
                .setup_future_usage_applied;

            // Connector-specific overrides (e.g. Datatrans Google Pay DPAN routing)
            // are resolved before the wallet can be replaced by its connector alias.
            // `None` retains the current per-flow config-based eligibility filters.
            let is_connector_tokenization_enabled = match connector_data
                .connector
                .get_connector_tokenization_override(
                    payment_method,
                    payment_method_type,
                    payment_data.get_payment_method_data(),
                ) {
                Some(decision) => decision.enabled,
                None => is_payment_method_tokenization_enabled_for_connector(
                    state,
                    &connector,
                    payment_method,
                    payment_method_type,
                    payment_data.get_payment_method_token(),
                    mandate_flow_enabled,
                    payment_data.get_payment_attempt().authentication_type,
                )?,
            };

            let single_use_token_decision = single_use_token::decide_single_use_token(
                &connector_data.connector,
                &connector_data.connector_name.to_string(),
                single_use_token_flow,
                get_pay_via_single_use_token_from_mca(
                    merchant_connector_account,
                    payment_method,
                    payment_method_type,
                ),
                payment_data.get_payment_method_data(),
                payment_data.get_payment_method_token(),
            )?;

            let is_network_transaction_id_flow = payment_data
                .get_mandate_id()
                .as_ref()
                .and_then(|inner| inner.mandate_reference_id.as_ref())
                .map(|mandate_reference| mandate_reference.is_network_mandate_id())
                .unwrap_or(false);

            let payment_method_action = Box::pin(decide_payment_method_tokenize_action(
                state,
                &connector,
                payment_method,
                payment_data.get_payment_intent().clone(),
                payment_data.get_token(),
                single_use_token_decision
                    .is_connector_tokenization_enabled(is_connector_tokenization_enabled),
                is_network_transaction_id_flow,
            ))
            .await?;

            let connector_tokenization_action = match payment_method_action {
                TokenizationAction::TokenizeInRouter => {
                    if !should_use_modular_pm_path {
                        let (_operation, payment_method_data, pm_id) = operation
                            .to_domain()?
                            .make_pm_data(
                                state,
                                payment_data,
                                validate_result.storage_scheme,
                                platform,
                                business_profile,
                                should_retry_with_pan,
                            )
                            .await?;
                        payment_data.set_payment_method_data(payment_method_data);
                        payment_data.set_payment_method_id_in_attempt(pm_id);
                    } else {
                        logger::debug!("Organization is eligible for PM Modular service, calling make_modular_pm_data");
                        let (payment_method_data, pm_id) =
                            helpers::make_modular_pm_data(payment_data)?;
                        payment_data.set_payment_method_data(payment_method_data);
                        payment_data.set_payment_method_id_in_attempt(pm_id);

                        // Same rule as the legacy flow: only payment method data the temporary
                        // locker supports is stored, so card details with a network transaction
                        // id are passed through untouched.
                        let (_, payment_token) = retrieve_payment_method_core(
                            &payment_data.get_payment_method_data().cloned(),
                            state,
                            payment_data.get_payment_intent(),
                            payment_data.get_payment_attempt(),
                            platform.get_provider(),
                            Some(business_profile),
                        )
                        .await
                        .attach_printable(
                            "Failed to store payment method data in vault in modular payment method flow",
                        )?;
                        payment_token.map(|data| payment_data.set_token(data));
                    }

                    TokenizationAction::SkipConnectorTokenization
                }
                TokenizationAction::TokenizeInConnector => TokenizationAction::TokenizeInConnector,
                TokenizationAction::TokenizeInConnectorAndRouter => {
                    if !should_use_modular_pm_path {
                        let (_operation, payment_method_data, pm_id) = operation
                            .to_domain()?
                            .make_pm_data(
                                state,
                                payment_data,
                                validate_result.storage_scheme,
                                platform,
                                business_profile,
                                should_retry_with_pan,
                            )
                            .await?;

                        payment_data.set_payment_method_data(payment_method_data);
                        payment_data.set_payment_method_id_in_attempt(pm_id);
                    } else {
                        logger::debug!("Organization is eligible for PM Modular service, calling make_modular_pm_data");
                        let (payment_method_data, pm_id) =
                            helpers::make_modular_pm_data(payment_data)?;
                        payment_data.set_payment_method_data(payment_method_data);
                        payment_data.set_payment_method_id_in_attempt(pm_id);

                        // Same rule as the legacy flow: only payment method data the temporary
                        // locker supports is stored, so card details with a network transaction
                        // id are passed through untouched.
                        let (_, payment_token) = retrieve_payment_method_core(
                            &payment_data.get_payment_method_data().cloned(),
                            state,
                            payment_data.get_payment_intent(),
                            payment_data.get_payment_attempt(),
                            platform.get_provider(),
                            Some(business_profile),
                        )
                        .await
                        .attach_printable(
                            "Failed to store payment method data in vault in modular payment method flow",
                        )?;
                        payment_token.map(|data| payment_data.set_token(data));
                    }
                    TokenizationAction::TokenizeInConnector
                }
                TokenizationAction::ConnectorToken(token) => {
                    payment_data.set_pm_token(token);
                    TokenizationAction::SkipConnectorTokenization
                }
                TokenizationAction::SkipConnectorTokenization => {
                    TokenizationAction::SkipConnectorTokenization
                }
            };
            (payment_data.to_owned(), connector_tokenization_action)
        }
        _ => (
            payment_data.to_owned(),
            TokenizationAction::SkipConnectorTokenization,
        ),
    };

    Ok(payment_data_and_tokenization_action)
}

#[cfg(feature = "v2")]
pub async fn tokenize_in_router_when_confirm_false_or_external_authentication<F, Req, D>(
    state: &SessionState,
    operation: &BoxedOperation<'_, F, Req, D>,
    payment_data: &mut D,
    validate_result: &operations::ValidateResult,
    merchant_key_store: &domain::MerchantKeyStore,
    customer: &Option<domain::Customer>,
    business_profile: &domain::Profile,
) -> RouterResult<D>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    todo!()
}

#[cfg(feature = "v1")]
pub async fn tokenize_in_router_when_confirm_false_or_external_authentication<F, Req, D>(
    state: &SessionState,
    operation: &BoxedOperation<'_, F, Req, D>,
    payment_data: &mut D,
    validate_result: &operations::ValidateResult,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    feature_config: &core_utils::FeatureConfig,
) -> RouterResult<D>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    // On confirm is false and only router related
    let is_external_authentication_requested = payment_data
        .get_payment_intent()
        .request_external_three_ds_authentication;
    let should_use_modular_pm_path = payment_data.get_payment_method_info().is_some_and(|pm| {
        feature_config.should_use_modular_pm_path(
            Some(pm.version),
            pm.compatibility_updated_at,
            Some(pm.last_modified),
        )
    });
    let payment_data =
        if !is_operation_confirm(operation) || is_external_authentication_requested == Some(true) {
            if !should_use_modular_pm_path {
                let (_operation, payment_method_data, pm_id) = operation
                    .to_domain()?
                    .make_pm_data(
                        state,
                        payment_data,
                        validate_result.storage_scheme,
                        platform,
                        business_profile,
                        false,
                    )
                    .await?;
                payment_data.set_payment_method_data(payment_method_data);
                if let Some(payment_method_id) = pm_id {
                    payment_data.set_payment_method_id_in_attempt(Some(payment_method_id));
                }
            } else {
                set_payment_method_from_token_for_modular_payment_method_flow(
                    state,
                    payment_data,
                    platform,
                )
                .await;
            }
            payment_data
        } else {
            payment_data
        };
    Ok(payment_data.to_owned())
}

#[cfg(feature = "v1")]
async fn set_payment_method_from_token_for_modular_payment_method_flow<F, D>(
    state: &SessionState,
    payment_data: &mut D,
    platform: &domain::Platform,
) where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let payment_method = match payment_data.get_token_data() {
        Some(storage::PaymentTokenData::TemporaryGeneric(generic_token_data)) => {
            logger::debug!("Using temporary token data");

            vault::Vault::get_payment_method_data_from_locker(
                state,
                &generic_token_data.token,
                platform.get_provider().get_key_store(),
            )
            .await
            .map(|(pm, _)| pm)
            .unwrap_or_else(|err| {
                logger::error!(
                    "Failed to fetch payment method from temp storage: {:?}",
                    err
                );
                None
            })
        }
        Some(
            storage::PaymentTokenData::Temporary(_)
            | storage::PaymentTokenData::Permanent(_)
            | storage::PaymentTokenData::PermanentCard(_)
            | storage::PaymentTokenData::AuthBankDebit(_)
            | storage::PaymentTokenData::WalletToken(_)
            | storage::PaymentTokenData::BankDebit(_)
            | storage::PaymentTokenData::BankRedirect(_),
        )
        | None => {
            logger::debug!(
                "No valid token data found: {:?}",
                payment_data.get_token_data()
            );
            None
        }
    };

    if let Some(payment_method) = payment_method {
        payment_data.set_payment_method_data(Some(payment_method));
    }
}

#[derive(Clone)]
pub struct MandateConnectorDetails {
    pub connector: String,
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
}

/// Fields extracted from a payment-update request payload that are needed to
/// compute the delta between the stored payment intent and the incoming update.
#[derive(Clone, Debug)]
pub struct PaymentDataUpdateRequestFields {
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub amount: Option<MinorUnit>,
    pub connector_attempt_metadata: Option<serde_json::Value>,
    pub connector_transaction_id: String,
    pub description: Option<String>,
    pub billing_descriptor: Option<common_payments_types::BillingDescriptor>,
    pub billing_address: Option<api_models::payments::AddressDetails>,
    pub metadata: Option<serde_json::Value>,
    pub merchant_order_reference_id: Option<String>,
    pub customer_document_details: Option<api_models::customers::CustomerDocumentDetails>,
    pub is_account_funded_transaction: Option<bool>,
    pub recipient_details: Option<api_models::payments::RecipientDetails>,
    pub sender_details: Option<api_models::sender::SenderDetails>,
}

#[derive(Clone)]
pub struct PaymentData<F>
where
    F: Clone,
{
    pub flow: PhantomData<F>,
    pub payment_intent: storage::PaymentIntent,
    pub payment_attempt: storage::PaymentAttempt,
    pub multiple_capture_data: Option<types::MultipleCaptureData>,
    pub amount: api::Amount,
    pub mandate_id: Option<mandates::MandateIds>,
    pub mandate_connector: Option<MandateConnectorDetails>,
    pub currency: storage_enums::Currency,
    pub setup_mandate: Option<MandateData>,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub address: PaymentAddress,
    pub token: Option<String>,
    pub token_data: Option<storage::PaymentTokenData>,
    pub confirm: Option<bool>,
    pub force_sync: Option<bool>,
    pub all_keys_required: Option<bool>,
    pub payment_method_data: Option<domain::PaymentMethodData>,
    pub payment_method_token: Option<PaymentMethodToken>,
    pub payment_method_info: Option<domain::PaymentMethod>,
    pub refunds: Vec<diesel_refund::Refund>,
    pub disputes: Vec<storage::Dispute>,
    pub attempts: Option<Vec<storage::PaymentAttempt>>,
    pub sessions_token: Vec<api::SessionToken>,
    pub card_cvc: Option<Secret<String>>,
    pub creds_identifier: Option<String>,
    pub pm_token: Option<String>,
    pub connector_customer_id: Option<String>,
    pub recurring_mandate_payment_data:
        Option<hyperswitch_domain_models::router_data::RecurringMandatePaymentData>,
    pub redirect_response: Option<api_models::payments::RedirectResponse>,
    pub surcharge_details: Option<types::SurchargeDetails>,
    pub frm_message: Option<FraudCheck>,
    pub payment_link_data: Option<api_models::payments::PaymentLinkResponse>,
    pub incremental_authorization_details: Option<IncrementalAuthorizationDetails>,
    pub authorizations: Vec<diesel_models::authorization::Authorization>,
    pub authentication: Option<domain::authentication::AuthenticationStore>,
    pub recurring_details: Option<RecurringDetails>,
    pub poll_config: Option<router_types::PollConfig>,
    pub tax_data: Option<TaxData>,
    pub session_id: Option<String>,
    pub service_details: Option<api_models::payments::CtpServiceDetails>,
    pub card_testing_guard_data:
        Option<hyperswitch_domain_models::card_testing_guard_data::CardTestingGuardData>,
    pub vault_operation: Option<domain_payments::VaultOperation>,
    pub vault_session_details: Option<api::VaultDetails>,
    pub threeds_method_comp_ind: Option<api_models::payments::ThreeDsCompletionIndicator>,
    pub whole_connector_response: Option<Secret<String>>,
    pub is_manual_retry_enabled: Option<bool>,
    pub is_l2_l3_enabled: bool,
    pub external_authentication_data: Option<api_models::payments::ExternalThreeDsData>,
    pub client_session_id: Option<id_type::ClientSessionId>,
    pub external_vault_pmd:
        Option<hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData>,
    /// Fields from the update request payload used to compare against
    /// the stored payment intent. Populated only for the payment-update flow.
    pub update_request_fields: Option<PaymentDataUpdateRequestFields>,
    /// The attempt and intent as they were fetched from the DB, before this flow mutated them.
    /// A UCS pre-call rejection restores the rows from these records.
    pub previous_db_records: (storage::PaymentAttempt, storage::PaymentIntent),
    /// Settlement metadata for the current capture, separate from the payment metadata.
    pub capture_feature_metadata: Option<api_models::payments::CaptureFeatureMetadata>,
}

/// Decrypts an Apple Pay wallet token for the pre-confirm eligibility check, using the specific
/// merchant connector account (MCA) that generated the wallet's session token. Fails open
/// (`Ok(None)`) when the MCA or its decrypt certificates can't be resolved; a genuine decrypt
/// failure (bad cert/key) still propagates as an `Err`.
#[cfg(feature = "v1")]
async fn decrypt_apple_pay_wallet_for_eligibility(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    merchant_connector_id: &id_type::MerchantConnectorAccountId,
    apple_pay_wallet_data: &domain::ApplePayWalletData,
) -> RouterResult<Option<domain::EligibilityPaymentMethodData>> {
    let payment_processing_details = state.accounts_store.find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                processor.get_account().get_id(),
                merchant_connector_id,
                processor.get_key_store(),
            )
        .await
        .inspect_err(|error| {
            logger::warn!(
                ?error,
                merchant_connector_id = merchant_connector_id.get_string_repr(),
                "failed to fetch the merchant connector account for Apple Pay eligibility decryption"
            )
        })
        .ok()
        .map(|merchant_connector_account| {
            helpers::MerchantConnectorAccountType::DbVal(Box::new(merchant_connector_account))
        });

    let payment_processing_details = match payment_processing_details {
        Some(merchant_connector_account) => {
            match check_apple_pay_metadata(
                state,
                Some(&merchant_connector_account),
                business_profile,
                processor,
            )
            .await
            {
                Some(domain::ApplePayFlow::DecryptAtApplication(payment_processing_details)) => {
                    Some(payment_processing_details)
                }
                Some(domain::ApplePayFlow::SkipDecryption) | None => {
                    logger::warn!(
                        merchant_connector_id = merchant_connector_id.get_string_repr(),
                        "Apple Pay decrypt-at-application not configured for this connector account; skipping eligibility decryption"
                    );
                    None
                }
            }
        }
        None => None,
    };

    match payment_processing_details {
        Some(payment_processing_details) => {
            let apple_pay_predecrypt =
                decrypt_apple_pay_wallet_data(&payment_processing_details, apple_pay_wallet_data)
                    .await?;

            Ok(Some(domain::EligibilityPaymentMethodData::Wallet(
                domain::WalletData::ApplePay(domain::ApplePayWalletData {
                    payment_data: common_types::payments::ApplePayPaymentData::Decrypted(
                        apple_pay_predecrypt,
                    ),
                    ..apple_pay_wallet_data.clone()
                }),
            )))
        }
        None => Ok(None),
    }
}

/// Decrypts a Google Pay wallet token for the pre-confirm eligibility check, using the specific
/// merchant connector account (MCA) that generated the wallet's session token. Fails open
/// (`Ok(None)`) when the MCA or its decrypt keys can't be resolved; a genuine decrypt failure
/// (bad key) still propagates as an `Err`.
#[cfg(feature = "v1")]
async fn decrypt_google_pay_wallet_for_eligibility(
    state: &SessionState,
    processor: &domain::Processor,
    merchant_connector_id: &id_type::MerchantConnectorAccountId,
    google_pay_wallet_data: &domain::GooglePayWalletData,
) -> RouterResult<Option<domain::EligibilityPaymentMethodData>> {
    let payment_processing_details = state.accounts_store.find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                processor.get_account().get_id(),
                merchant_connector_id,
                processor.get_key_store(),
            )
        .await
        .inspect_err(|error| {
            logger::warn!(
                ?error,
                merchant_connector_id = merchant_connector_id.get_string_repr(),
                "failed to fetch the merchant connector account for Google Pay eligibility decryption"
            )
        })
        .ok()
        .map(|merchant_connector_account| {
            helpers::MerchantConnectorAccountType::DbVal(Box::new(merchant_connector_account))
        })
        .and_then(|merchant_connector_account| {
            get_google_pay_connector_wallet_details(state, &merchant_connector_account).or_else(
                || {
                    logger::warn!(
                        merchant_connector_id = merchant_connector_id.get_string_repr(),
                        "Google Pay decrypt keys not configured for this connector account; skipping eligibility decryption"
                    );
                    None
                },
            )
        });

    match payment_processing_details {
        Some(payment_processing_details) => {
            let google_pay_predecrypt =
                decrypt_google_pay_wallet_data(&payment_processing_details, google_pay_wallet_data)
                    .await?;

            Ok(Some(domain::EligibilityPaymentMethodData::Wallet(
                domain::WalletData::GooglePay(domain::GooglePayWalletData {
                    tokenization_data: common_types::payments::GpayTokenizationData::Decrypted(
                        google_pay_predecrypt,
                    ),
                    ..google_pay_wallet_data.clone()
                }),
            )))
        }
        None => Ok(None),
    }
}

#[cfg(feature = "v1")]
#[derive(Clone)]
pub struct PaymentEligibilityData {
    pub payment_method_data: Option<domain::EligibilityPaymentMethodData>,
    pub payment_intent: storage::PaymentIntent,
    pub browser_info: Option<pii::SecretSerdeValue>,
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
}

#[cfg(feature = "v1")]
impl PaymentEligibilityData {
    pub async fn from_request(
        state: &SessionState,
        platform: &domain::Platform,
        payments_eligibility_request: &api_models::payments::PaymentsEligibilityCheckRequest,
    ) -> CustomResult<Self, errors::ApiErrorResponse> {
        payments_eligibility_request
            .validate_payment_method_input()
            .switch()?;
        let payment_intent = state
            .store
            .find_payment_intent_by_payment_id_processor_merchant_id(
                &payments_eligibility_request.payment_id,
                &platform.get_processor().get_processor_merchant_id(),
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

        helpers::authenticate_client_secret(
            payments_eligibility_request
                .client_secret
                .as_ref()
                .map(|cs| cs.peek()),
            &payment_intent,
        )?;

        let payment_method_data = match &payments_eligibility_request.payment_token {
            Some(payment_token) => {
                let profile_id = payment_intent
                    .profile_id
                    .as_ref()
                    .ok_or(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("profile_id not found in payment intent")?;

                Self::resolve_payment_token_to_method_data(
                    state,
                    platform,
                    payment_token,
                    payments_eligibility_request.payment_method_type,
                    profile_id,
                )
                .await
                .attach_printable("Failed to resolve payment token to payment method data")?
            }
            None => payments_eligibility_request
                .payment_method_data
                .as_ref()
                .and_then(|pmd| pmd.payment_method_data.clone())
                .map(domain::EligibilityPaymentMethodData::from),
        };

        let browser_info = payments_eligibility_request
            .browser_info
            .clone()
            .map(|browser_info| {
                serde_json::to_value(browser_info)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Unable to encode browser info")
            })
            .transpose()?
            .map(pii::SecretSerdeValue::new);

        let wallet_payment_method_type = match &payment_method_data {
            Some(domain::EligibilityPaymentMethodData::Wallet(domain::WalletData::GooglePay(
                google_pay_data,
            ))) if google_pay_data
                .tokenization_data
                .get_decrypted_google_pay_payment_data_optional()
                .is_none() =>
            {
                Some(storage_enums::PaymentMethodType::GooglePay)
            }
            Some(domain::EligibilityPaymentMethodData::Wallet(domain::WalletData::ApplePay(
                apple_pay_data,
            ))) if apple_pay_data
                .payment_data
                .get_decrypted_apple_pay_payment_data_optional()
                .is_none() =>
            {
                Some(storage_enums::PaymentMethodType::ApplePay)
            }
            _ => None,
        };

        let merchant_connector_id = match wallet_payment_method_type {
            Some(payment_method_type) => {
                Self::resolve_wallet_merchant_connector_id_from_pre_routing(
                    state,
                    platform,
                    &payment_intent,
                    payment_method_type,
                )
                .await?
            }
            None => None,
        };

        Ok(Self {
            payment_method_data,
            browser_info,
            payment_intent,
            merchant_connector_id,
        })
    }

    /// Reads the MCA that will decrypt the wallet token from `pre_routing_results`, written to
    /// the attempt by `list_payment_methods`. `None` when pre-routing has not run: callers fail
    /// open rather than block.
    async fn resolve_wallet_merchant_connector_id_from_pre_routing(
        state: &SessionState,
        platform: &domain::Platform,
        payment_intent: &storage::PaymentIntent,
        payment_method_type: storage_enums::PaymentMethodType,
    ) -> CustomResult<Option<id_type::MerchantConnectorAccountId>, errors::ApiErrorResponse> {
        let payment_attempt = state
            .store
            .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                &payment_intent.payment_id,
                &domain::ProcessorMerchantId::from(payment_intent.processor_merchant_id.clone()),
                &payment_intent.active_attempt.get_id(),
                platform.get_processor().get_storage_scheme(),
                platform.get_processor().get_key_store(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
            .attach_printable(
                "Error while fetching the payment attempt to resolve the wallet pre-routing connector",
            )?;

        Ok(payment_attempt
            .straight_through_algorithm
            .and_then(|straight_through_algorithm| {
                straight_through_algorithm
                    .parse_value::<storage::PaymentRoutingInfo>("PaymentRoutingInfo")
                    .inspect_err(|error| {
                        logger::warn!(
                            ?error,
                            "failed to parse straight_through_algorithm as PaymentRoutingInfo for eligibility check"
                        )
                    })
                    .ok()
            })
            .and_then(|routing_info| routing_info.pre_routing_results)
            .and_then(|mut pre_routing_results| pre_routing_results.remove(&payment_method_type))
            .and_then(|pre_routing_choice| match pre_routing_choice {
                storage::PreRoutingConnectorChoice::Single(routable_connector) => {
                    Some(routable_connector)
                }
                storage::PreRoutingConnectorChoice::Multiple(routable_connector_list) => {
                    routable_connector_list.into_iter().next()
                }
            })
            .and_then(|routable_connector| routable_connector.merchant_connector_id))
    }

    /// Resolves a `payment_token` to raw card data for blocklist checks: modular
    /// organizations fetch from the PM Modular Service directly; legacy organizations
    /// resolve the Redis token to the payment method DB record, escalating to the
    /// modular service when the record itself is modular, and reading raw card data
    /// from the locker otherwise.
    async fn resolve_payment_token_to_method_data(
        state: &SessionState,
        platform: &domain::Platform,
        payment_token: &Secret<String>,
        payment_method_type: common_enums::PaymentMethod,
        profile_id: &id_type::ProfileId,
    ) -> CustomResult<Option<domain::EligibilityPaymentMethodData>, errors::ApiErrorResponse> {
        let dimensions = Dimensions::new()
            .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
            .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
        let feature_config = core_utils::get_feature_config(state, platform, &dimensions).await;

        if feature_config.is_payment_method_modular_allowed {
            logger::info!("Resolving payment token via PM Modular Service for eligibility check");
            // Permanent tokens carry the underlying payment_method_id; any other token
            // type (or a Redis miss) is treated as the payment_method_id itself.
            let payment_token = payment_token.peek();
            let payment_method_id = match helpers::retrieve_payment_token_data(
                state,
                payment_token.clone(),
                Some(payment_method_type),
            )
            .await
            {
                Ok(storage::PaymentTokenData::Permanent(card_token_data))
                | Ok(storage::PaymentTokenData::PermanentCard(card_token_data)) => card_token_data
                    .payment_method_id
                    .unwrap_or_else(|| payment_token.clone()),
                _ => payment_token.clone(),
            };

            let pm_response = pm_transformers::fetch_payment_method_from_modular_service(
                state,
                platform,
                profile_id,
                payment_method_id.as_str(),
                None,  // CVC is not collected during the eligibility check
                true,  // fetch raw card detail from the internal vault
                false, // an eligibility check is not a payment
            )
            .await
            .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
            .attach_printable("Failed to fetch payment method from modular service")?;

            Ok(pm_response
                .raw_payment_method_data
                .map(domain::EligibilityPaymentMethodData::from))
        } else {
            let token_data = helpers::retrieve_payment_token_data(
                state,
                payment_token.peek().clone(),
                Some(payment_method_type),
            )
            .await
            .change_context(errors::ApiErrorResponse::UnprocessableEntity {
                message: "Invalid or expired payment token".to_string(),
            })
            .attach_printable("Failed to retrieve payment token data from storage")?;

            let payment_method_record = helpers::retrieve_payment_method_from_db_with_token_data(
                state,
                platform.get_provider().get_key_store(),
                &token_data,
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .attach_printable("Failed to retrieve payment method from DB")?;

            match payment_method_record {
                Some(payment_method)
                    if feature_config.should_use_modular_pm_path(
                        Some(payment_method.version),
                        payment_method.compatibility_updated_at,
                        Some(payment_method.last_modified),
                    ) =>
                {
                    logger::debug!(
                        "Payment method is modular, fetching payment method from PM Modular Service"
                    );
                    let pm_response = pm_transformers::fetch_payment_method_from_modular_service(
                        state,
                        platform,
                        profile_id,
                        payment_method.get_id(),
                        None,  // CVC is not collected during the eligibility check
                        true,  // fetch raw card detail from the internal vault
                        false, // an eligibility check is not a payment
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
                    .attach_printable("Failed to fetch payment method from modular service")?;

                    Ok(pm_response
                        .raw_payment_method_data
                        .map(domain::EligibilityPaymentMethodData::from))
                }
                payment_method_record => {
                    Self::read_payment_method_data_from_locker(
                        state,
                        platform,
                        &token_data,
                        payment_method_record,
                    )
                    .await
                }
            }
        }
    }

    /// Reads raw card data from the locker for permanent card tokens using the
    /// prefetched token data and payment method DB record.
    async fn read_payment_method_data_from_locker(
        state: &SessionState,
        platform: &domain::Platform,
        token_data: &storage::PaymentTokenData,
        payment_method_record: Option<domain::PaymentMethod>,
    ) -> CustomResult<Option<domain::EligibilityPaymentMethodData>, errors::ApiErrorResponse> {
        let payment_method_data = match token_data {
            storage::PaymentTokenData::PermanentCard(card_token) => {
                // Read full card data from the locker using the DB record.
                let pm_record = payment_method_record
                    .get_required_value("PaymentMethod")
                    .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
                    .attach_printable(
                        "PaymentMethod DB record required for permanent card token",
                    )?;

                let customer_id = pm_record
                    .customer_id
                    .clone()
                    .get_required_value("customer_id")
                    .change_context(errors::ApiErrorResponse::InternalServerError)?;

                let locker_id = card_token
                    .locker_id
                    .as_ref()
                    .ok_or(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Missing locker_id in PermanentCard token data")?;
                let card = Box::pin(helpers::fetch_card_details_from_locker(
                    state,
                    &customer_id,
                    platform,
                    locker_id,
                    None, // no CardToken CVC for eligibility
                    None, // no co-badged data needed
                    pm_record.clone(),
                ))
                .await
                .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
                .attach_printable("Failed to retrieve card from locker")?;

                Some(domain::EligibilityPaymentMethodData::from(
                    domain::PaymentMethodData::Card(card),
                ))
            }
            // Wallet and other token types: no raw card data available via this path.
            storage::PaymentTokenData::Temporary(_)
            | storage::PaymentTokenData::TemporaryGeneric(_)
            | storage::PaymentTokenData::Permanent(_)
            | storage::PaymentTokenData::AuthBankDebit(_)
            | storage::PaymentTokenData::WalletToken(_)
            | storage::PaymentTokenData::BankDebit(_)
            | storage::PaymentTokenData::BankRedirect(_) => None,
        };

        Ok(payment_method_data)
    }
}

#[derive(Clone, serde::Serialize, Debug)]
pub struct TaxData {
    pub shipping_details: hyperswitch_domain_models::address::Address,
    pub payment_method_type: enums::PaymentMethodType,
}

#[derive(Clone, serde::Serialize, Debug)]
pub struct PaymentEvent {
    payment_intent: storage::PaymentIntent,
    payment_attempt: storage::PaymentAttempt,
}

impl<F: Clone> PaymentData<F> {
    // Get the method by which a card is discovered during a payment
    #[cfg(feature = "v1")]
    fn get_card_discovery_for_card_payment_method(&self) -> Option<common_enums::CardDiscovery> {
        match self.payment_attempt.payment_method {
            Some(storage_enums::PaymentMethod::Card) => {
                if self.is_saved_card_cit()
                    || self
                        .token_data
                        .as_ref()
                        .is_some_and(storage::PaymentTokenData::is_permanent_card)
                {
                    Some(common_enums::CardDiscovery::SavedCard)
                } else if self.service_details.is_some() {
                    Some(common_enums::CardDiscovery::ClickToPay)
                } else {
                    Some(common_enums::CardDiscovery::Manual)
                }
            }
            _ => None,
        }
    }

    fn to_event(&self) -> PaymentEvent {
        PaymentEvent {
            payment_intent: self.payment_intent.clone(),
            payment_attempt: self.payment_attempt.clone(),
        }
    }

    /// Whether this payment refers to a saved wallet: by payment token, or by
    /// `recurring_details.payment_method_id`, where it has no token data.
    #[cfg(feature = "v1")]
    pub fn is_saved_wallet_mit(&self) -> bool {
        match self.token_data {
            Some(storage::PaymentTokenData::WalletToken(_)) => true,
            None => matches!(
                self.recurring_details,
                Some(RecurringDetails::PaymentMethodId(_))
            ),
            Some(_) => false,
        }
    }
}

impl EventInfo for PaymentEvent {
    type Data = Self;
    fn data(&self) -> error_stack::Result<Self::Data, events::EventsError> {
        Ok(self.clone())
    }

    fn key(&self) -> String {
        "payment".to_string()
    }
}

#[derive(Debug, Default, Clone)]
pub struct IncrementalAuthorizationDetails {
    pub additional_amount: MinorUnit,
    pub total_amount: MinorUnit,
    pub reason: Option<String>,
    pub authorization_id: Option<String>,
}

pub async fn get_payment_link_response_from_id(
    state: &SessionState,
    payment_link_id: &str,
) -> CustomResult<api_models::payments::PaymentLinkResponse, errors::ApiErrorResponse> {
    let db = &*state.store;

    let payment_link_object = db
        .find_payment_link_by_payment_link_id(payment_link_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentLinkNotFound)?;

    Ok(api_models::payments::PaymentLinkResponse {
        link: payment_link_object.link_to_pay.clone(),
        secure_link: payment_link_object.secure_link,
        payment_link_id: payment_link_object.payment_link_id,
    })
}

#[cfg(feature = "v1")]
pub fn if_not_create_change_operation<'a, Op, F>(
    status: storage_enums::IntentStatus,
    confirm: Option<bool>,
    flow_kind: operations::PaymentFlowKind,
    current: &'a Op,
) -> BoxedOperation<'a, F, api::PaymentsRequest, PaymentData<F>>
where
    F: Send + Clone + Sync,
    Op: Operation<F, api::PaymentsRequest, Data = PaymentData<F>> + Send + Sync,
    &'a Op: Operation<F, api::PaymentsRequest, Data = PaymentData<F>>,
    PaymentStatus: Operation<F, api::PaymentsRequest, Data = PaymentData<F>>,
    &'a PaymentStatus: Operation<F, api::PaymentsRequest, Data = PaymentData<F>>,
{
    if confirm.unwrap_or(false) {
        // Single-call create+confirm: hand off to the confirm operation matching the core that
        // invoked create. The external vault proxy core needs the proxy confirm so that the
        // downstream connector call uses the vault-proxy flow.
        match flow_kind {
            operations::PaymentFlowKind::ExternalVaultProxy => {
                Box::new(PaymentExternalVaultProxyConfirm)
            }
            operations::PaymentFlowKind::Standard => Box::new(PaymentConfirm),
        }
    } else {
        match status {
            storage_enums::IntentStatus::RequiresConfirmation
            | storage_enums::IntentStatus::RequiresCustomerAction
            | storage_enums::IntentStatus::RequiresPaymentMethod => Box::new(current),
            _ => Box::new(&PaymentStatus),
        }
    }
}

#[cfg(feature = "v1")]
pub fn is_confirm<'a, F: Clone + Send, R, Op>(
    operation: &'a Op,
    confirm: Option<bool>,
) -> BoxedOperation<'a, F, R, PaymentData<F>>
where
    PaymentConfirm: Operation<F, R, Data = PaymentData<F>>,
    &'a PaymentConfirm: Operation<F, R, Data = PaymentData<F>>,
    Op: Operation<F, R, Data = PaymentData<F>> + Send + Sync,
    &'a Op: Operation<F, R, Data = PaymentData<F>>,
{
    if confirm.unwrap_or(false) {
        Box::new(&PaymentConfirm)
    } else {
        Box::new(operation)
    }
}

#[cfg(feature = "v1")]
pub fn should_call_connector<Op: Debug, F: Clone, D>(
    operation: &Op,
    payment_data: &D,
    call_connector_action: CallConnectorAction,
) -> bool
where
    D: OperationSessionGetters<F> + Send + Sync + Clone,
{
    match format!("{operation:?}").as_str() {
        "PaymentConfirm" => true,
        "PaymentExternalVaultProxyConfirm" => true,
        "PaymentStart" => {
            !matches!(
                payment_data.get_payment_intent().status,
                storage_enums::IntentStatus::Failed | storage_enums::IntentStatus::Succeeded
            ) && payment_data
                .get_payment_attempt()
                .authentication_data
                .is_none()
        }
        "PaymentStatus" => {
            let in_progress = matches!(
                payment_data.get_payment_intent().status,
                storage_enums::IntentStatus::Processing
                    | storage_enums::IntentStatus::RequiresCustomerAction
                    | storage_enums::IntentStatus::RequiresMerchantAction
                    | storage_enums::IntentStatus::RequiresCapture
                    | storage_enums::IntentStatus::PartiallyCapturedAndCapturable
            );

            // Allow only capture failure webhooks to be processed over succeeded payments.
            // This prevents out-of-order processing issues where other webhooks (e.g., pending)
            // could interfere with settled payments.
            let capture_failure_webhook_over_success_payment = matches!(
                payment_data.get_payment_intent().status,
                storage_enums::IntentStatus::Succeeded
            ) && matches!(
                call_connector_action,
                CallConnectorAction::HandleResponse {
                    event_type: Some(
                        storage_enums::IncomingWebhookEventType::PaymentIntentCaptureFailure
                    ),
                    ..
                }
            );

            let force_sync = payment_data.get_force_sync().unwrap_or(false);

            payment_data.get_all_keys_required().unwrap_or(false)
                || (in_progress && force_sync)
                || capture_failure_webhook_over_success_payment
        }
        "PaymentCancel" => {
            let flow_name = core_utils::get_flow_name::<F>().unwrap_or_default();
            match flow_name.as_str() {
                "Void" => matches!(
                    payment_data.get_payment_intent().status,
                    storage_enums::IntentStatus::RequiresCapture
                        | storage_enums::IntentStatus::PartiallyCapturedAndCapturable
                ),
                "PreAuthorizeVoid" => matches!(
                    payment_data.get_payment_intent().status,
                    storage_enums::IntentStatus::RequiresCustomerAction
                        | storage_enums::IntentStatus::Processing
                ),
                _ => false,
            }
        }
        "PaymentCancelPostCapture" => matches!(
            payment_data.get_payment_intent().status,
            storage_enums::IntentStatus::Succeeded
                | storage_enums::IntentStatus::PartiallyCaptured
                | storage_enums::IntentStatus::PartiallyCapturedAndCapturable
        ),
        "PaymentCancelPostCaptureSync" => payment_data
            .get_payment_intent()
            .is_post_capture_void_pending(),
        "PaymentCapture" => {
            matches!(
                payment_data.get_payment_intent().status,
                storage_enums::IntentStatus::RequiresCapture
                    | storage_enums::IntentStatus::PartiallyAuthorizedAndRequiresCapture
                    | storage_enums::IntentStatus::PartiallyCapturedAndCapturable
            ) || (matches!(
                payment_data.get_payment_intent().status,
                storage_enums::IntentStatus::Processing
            ) && matches!(
                payment_data.get_capture_method(),
                Some(storage_enums::CaptureMethod::ManualMultiple)
            ))
        }
        "CompleteAuthorize" => true,
        "PaymentApprove" => true,
        "PaymentReject" => true,
        "PaymentSession" => true,
        "PaymentSessionUpdate" => true,
        "PaymentPostSessionTokens" => true,
        "PaymentUpdateMetadata" => true,
        "PaymentUpdate" => {
            matches!(
                payment_data.get_payment_intent().status,
                storage_enums::IntentStatus::RequiresCustomerAction
            )
        }
        "PaymentExtendAuthorization" => matches!(
            payment_data.get_payment_intent().status,
            storage_enums::IntentStatus::RequiresCapture
                | storage_enums::IntentStatus::PartiallyAuthorizedAndRequiresCapture
        ),
        "PaymentIncrementalAuthorization" => matches!(
            payment_data.get_payment_intent().status,
            storage_enums::IntentStatus::RequiresCapture
        ),
        "PaymentRecurrence" => matches!(
            payment_data.get_payment_intent().status,
            storage_enums::IntentStatus::RequiresCustomerAction
        ),
        _ => false,
    }
}

pub fn is_operation_confirm<Op: Debug>(operation: &Op) -> bool {
    matches!(format!("{operation:?}").as_str(), "PaymentConfirm")
}

pub fn is_operation_complete_authorize<Op: Debug>(operation: &Op) -> bool {
    matches!(format!("{operation:?}").as_str(), "CompleteAuthorize")
}

#[cfg(feature = "v1")]
pub async fn add_process_sync_task(
    db: &dyn StorageInterface,
    payment_attempt: &storage::PaymentAttempt,
    schedule_time: time::PrimitiveDateTime,
    application_source: enums::ApplicationSource,
) -> CustomResult<(), errors::StorageError> {
    let tracking_data = api::PaymentsRetrieveRequest {
        force_sync: true,
        merchant_id: Some(payment_attempt.merchant_id.clone()),
        resource_id: api::PaymentIdType::PaymentAttemptId(payment_attempt.get_id().to_owned()),
        ..Default::default()
    };
    let runner = storage::ProcessTrackerRunner::PaymentsSyncWorkflow;
    let task = "PAYMENTS_SYNC";
    let tag = ["SYNC", "PAYMENT"];
    let process_tracker_id = pt_utils::get_process_tracker_id(
        runner,
        task,
        payment_attempt.get_id(),
        &payment_attempt.merchant_id,
    );
    let tracking_data = tracking_data
        .encode_to_value()
        .change_context(errors::StorageError::SerializationFailed)?;

    if let Some(existing_process) = db.find_process_by_id(&process_tracker_id).await? {
        db.as_scheduler()
            .update_process(
                existing_process,
                storage::ProcessTrackerUpdate::Update {
                    name: Some(task.to_string()),
                    retry_count: Some(0),
                    schedule_time: Some(schedule_time),
                    tracking_data: Some(tracking_data),
                    business_status: Some(storage::business_status::PENDING.to_string()),
                    status: Some(storage_enums::ProcessTrackerStatus::New),
                    updated_at: Some(common_utils::date_time::now()),
                },
            )
            .await?;
    } else {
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
    }

    Ok(())
}

#[cfg(feature = "v1")]
pub async fn add_process_post_capture_void_sync_task(
    db: &dyn StorageInterface,
    payment_attempt: &storage::PaymentAttempt,
    schedule_time: time::PrimitiveDateTime,
    application_source: enums::ApplicationSource,
) -> CustomResult<(), errors::StorageError> {
    let tracking_data = api::PaymentsPostCaptureVoidSyncTrackingData {
        payment_id: payment_attempt.payment_id.clone(),
        merchant_id: payment_attempt.merchant_id.clone(),
    };
    let runner = storage::ProcessTrackerRunner::PaymentsPostCaptureVoidSyncWorkflow;
    let task = "PAYMENTS_POST_CAPTURE_VOID_SYNC";
    let tag = ["POST_CAPTURE_VOID_SYNC", "PAYMENT"];
    let process_tracker_id = pt_utils::get_process_tracker_id(
        runner,
        task,
        payment_attempt.get_id(),
        &payment_attempt.merchant_id,
    );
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

#[cfg(feature = "v2")]
pub async fn reset_process_sync_task(
    db: &dyn StorageInterface,
    payment_attempt: &storage::PaymentAttempt,
    schedule_time: time::PrimitiveDateTime,
) -> Result<(), errors::ProcessTrackerError> {
    todo!()
}

#[cfg(feature = "v1")]
pub async fn reset_process_sync_task(
    db: &dyn StorageInterface,
    payment_attempt: &storage::PaymentAttempt,
    schedule_time: time::PrimitiveDateTime,
    task: &str,
    runner: storage::ProcessTrackerRunner,
) -> Result<(), errors::ProcessTrackerError> {
    let process_tracker_id = pt_utils::get_process_tracker_id(
        runner,
        task,
        payment_attempt.get_id(),
        &payment_attempt.merchant_id,
    );
    let psync_process = db
        .find_process_by_id(&process_tracker_id)
        .await?
        .ok_or(errors::ProcessTrackerError::ProcessFetchingFailed)?;
    db.as_scheduler()
        .reset_process(psync_process, schedule_time)
        .await?;
    Ok(())
}

#[cfg(feature = "v1")]
pub fn update_straight_through_routing<F, D>(
    payment_data: &mut D,
    request_straight_through: serde_json::Value,
) -> CustomResult<(), errors::ParsingError>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let _: api_models::routing::StaticRoutingAlgorithm = request_straight_through
        .clone()
        .parse_value("RoutingAlgorithm")
        .attach_printable("Invalid straight through routing rules format")?;

    payment_data.set_straight_through_algorithm_in_payment_attempt(request_straight_through);

    Ok(())
}

#[cfg(feature = "v1")]
pub fn is_pre_network_tokenization_enabled(
    state: &SessionState,
    business_profile: &domain::Profile,
    customer_acceptance: Option<Secret<serde_json::Value>>,
    connector_name: enums::Connector,
) -> bool {
    let ntid_supported_connectors = &state
        .conf
        .network_transaction_id_supported_connectors
        .connector_list;

    let is_nt_supported_connector = ntid_supported_connectors.contains(&connector_name);

    business_profile.is_network_tokenization_enabled
        && business_profile.is_pre_network_tokenization_enabled
        && customer_acceptance.is_some()
        && is_nt_supported_connector
}

#[cfg(feature = "v1")]
pub async fn get_vault_operation_for_pre_network_tokenization(
    state: &SessionState,
    customer_id: id_type::CustomerId,
    card_data: &hyperswitch_domain_models::payment_method_data::Card,
    skip_call_to_cau: Option<bool>,
) -> payments::VaultOperation {
    let pre_tokenization_response = Box::pin(tokenization::pre_payment_tokenization(
        state,
        customer_id,
        card_data,
        skip_call_to_cau,
    ))
    .await
    .ok();
    match pre_tokenization_response {
        Some((Some(token_response), Some(token_ref))) => {
            let token_data = domain::NetworkTokenData::from(token_response);
            let network_token_data_for_vault = payments::NetworkTokenDataForVault {
                network_token_data: token_data.clone(),
                network_token_req_ref_id: token_ref,
            };

            payments::VaultOperation::SaveCardAndNetworkTokenData(Box::new(
                payments::CardAndNetworkTokenDataForVault {
                    card_data: card_data.clone(),
                    network_token: network_token_data_for_vault.clone(),
                },
            ))
        }
        Some((None, Some(token_ref))) => {
            payments::VaultOperation::SaveCardData(payments::CardDataForVault {
                card_data: card_data.clone(),
                network_token_req_ref_id: Some(token_ref),
            })
        }
        _ => payments::VaultOperation::SaveCardData(payments::CardDataForVault {
            card_data: card_data.clone(),
            network_token_req_ref_id: None,
        }),
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn choose_connector<F, Req, D>(
    operation: &BoxedOperation<'_, F, Req, D>,
    state: &SessionState,
    req: &Req,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    feature_config: &core_utils::FeatureConfig,
    payment_data: &mut D,
    eligible_connectors: Option<&Vec<enums::RoutableConnectors>>,
    mandate_type: Option<api::MandateTransactionType>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    call_connector_action: CallConnectorAction,
    customer_preferred_connectors: Option<pii::SecretSerdeValue>,
) -> RouterResult<(Option<ConnectorCallType>, bool)>
where
    F: Send + Clone + 'static,
    Req: Authenticate,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let connector_choice = operation
        .to_domain()?
        .get_connector(
            processor,
            &state.clone(),
            req,
            payment_data.get_payment_intent(),
        )
        .await?;

    let transaction_data = core_routing::PaymentsDslInput::new(
        payment_data.get_setup_mandate(),
        payment_data.get_payment_attempt(),
        payment_data.get_payment_intent(),
        payment_data.get_payment_method_data(),
        payment_data.get_address(),
        payment_data.get_recurring_details(),
        payment_data.get_currency(),
    );

    let fallback_config = routing_helpers::get_merchant_default_config(
        &*state.clone().store,
        business_profile.get_id().get_string_repr(),
        &transaction_type_from_payments_dsl(&transaction_data),
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("euclid: failed to fetch fallback config")?;

    let is_connector_trigger = matches!(call_connector_action, CallConnectorAction::Trigger);
    let mut wallet_session_override = false;
    let connector = match routing::make_dsl_input(&transaction_data).inspect_err(|err| {
        logger::error!(
            error=?err,
            "euclid: make_dsl_input failed, falling back"
        );
    }) {
        Ok(mut backend_input) => {
            let transaction_type = enums::TransactionType::Payment;

            if should_call_connector(operation, payment_data, call_connector_action) {
                if matches!(&connector_choice, api::ConnectorChoice::Decide) {
                    routing::wallet_issuer::enrich_wallet_issuer_country(
                        state,
                        processor,
                        business_profile,
                        &transaction_data,
                        &mut backend_input,
                    )
                    .await;
                }
                Some(match connector_choice {
                    api::ConnectorChoice::SessionMultiple(connectors) => {
                        let routing_output = perform_session_token_routing(
                            state.clone(),
                            processor,
                            business_profile,
                            payment_data,
                            connectors,
                            fallback_config,
                            backend_input,
                            transaction_type,
                            dimensions,
                        )
                        .await?;
                        ConnectorCallType::SessionMultiple(routing_output)
                    }

                    api::ConnectorChoice::StraightThrough(straight_through) => {
                        perform_routing_for_connector_selection(
                            state,
                            processor,
                            business_profile,
                            feature_config,
                            payment_data,
                            Some(straight_through),
                            eligible_connectors,
                            mandate_type,
                            dimensions,
                            fallback_config,
                            backend_input,
                            customer_preferred_connectors,
                        )
                        .await?
                        .0
                    }

                    api::ConnectorChoice::Decide => {
                        let attempt = payment_data.get_payment_attempt();
                        let wallet_confirm = is_connector_trigger
                            && matches!(
                                attempt.payment_method_type,
                                Some(
                                    enums::PaymentMethodType::ApplePay
                                        | enums::PaymentMethodType::GooglePay
                                )
                            )
                            && is_operation_confirm(operation)
                            && payment_data.get_payment_intent().attempt_count == 1
                            && attempt.connector.is_none()
                            && attempt.get_connector_payment_id().is_none()
                            && attempt.authentication_data.is_none()
                            && payment_data.get_creds_identifier().is_none()
                            && !req.is_external_three_ds_data_passed_by_merchant();
                        let (connector, pre_routed) = perform_routing_for_connector_selection(
                            state,
                            processor,
                            business_profile,
                            feature_config,
                            payment_data,
                            None,
                            eligible_connectors,
                            mandate_type,
                            dimensions,
                            fallback_config,
                            backend_input,
                            customer_preferred_connectors,
                        )
                        .await?;
                        wallet_session_override = wallet_confirm && pre_routed;
                        connector
                    }
                })
            } else if let api::ConnectorChoice::StraightThrough(algorithm) = connector_choice {
                update_straight_through_routing(payment_data, algorithm)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to update straight through routing algorithm")?;

                None
            } else {
                None
            }
        }
        Err(_) => {
            let fallback_routing_data =
                core_routing::convert_fallback_to_connector_routing_data(state, &fallback_config)?;

            Some(ConnectorCallType::Retryable(fallback_routing_data))
        }
    };
    Ok((connector, wallet_session_override))
}

async fn get_eligible_connector_for_proxy<T: core_routing::GetRoutableConnectorsForChoice, F, D>(
    state: &SessionState,
    key_store: &domain::MerchantKeyStore,
    payment_data: &mut D,
    connector_choice: T,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    business_profile: &domain::Profile,
) -> RouterResult<api::ConnectorData>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    // Since this flow will only be used in the MIT flow, recurring details are mandatory.
    let recurring_payment_details = payment_data
        .get_recurring_details()
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable("Failed to fetch recurring details for mit")?;

    let proxy_connector_filters = get_proxy_connector_filters(state, recurring_payment_details)?;

    let eligible_connector_data_list = connector_choice
        .get_routable_connectors(state, dimensions, business_profile, payment_data)
        .await?
        .filter_proxy_flow_supported_connectors(proxy_connector_filters)
        .construct_dsl_and_perform_eligibility_analysis(
            state,
            key_store,
            payment_data,
            business_profile,
        )
        .await
        .attach_printable("Failed to fetch eligible connector data")?;

    let eligible_connector_data = eligible_connector_data_list
        .first()
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable(
            "No eligible connector found for the network transaction id based mit flow",
        )?;

    Ok(eligible_connector_data.clone())
}

pub fn get_proxy_connector_filters(
    state: &SessionState,
    recurring_details: &RecurringDetails,
) -> RouterResult<HashSet<String>> {
    match recurring_details {
        RecurringDetails::NetworkTransactionIdAndCardDetails(_)
        | RecurringDetails::NetworkTransactionIdAndDecryptedWalletTokenDetails(_)
        | RecurringDetails::NetworkTransactionIdAndVaultCardDetails(_)
        | RecurringDetails::NetworkTokenWithVaultCardFallback(_)
        | RecurringDetails::NetworkTransactionIdAndNetworkTokenDetails(_) => Ok(state
            .conf
            .network_transaction_id_supported_connectors
            .connector_list
            .iter()
            .map(|value| value.to_string())
            .collect::<HashSet<_>>()),
        RecurringDetails::CardWithLimitedData(_) => Ok(state
            .conf
            .card_only_mit_supported_connectors
            .connector_list
            .iter()
            .map(|value| value.to_string())
            .collect::<HashSet<_>>()),
        RecurringDetails::MandateId(_)
        | RecurringDetails::PaymentMethodId(_)
        | RecurringDetails::ProcessorPaymentToken(_) => {
            Err(errors::ApiErrorResponse::NotSupported {
                message: "Recurring Flow via Proxy not Supported".to_string(),
            }
            .into())
        }
    }
}

async fn get_eligible_connector_for_vault_card_proxy<
    T: core_routing::GetRoutableConnectorsForChoice,
    F,
    D,
>(
    state: &SessionState,
    key_store: &domain::MerchantKeyStore,
    payment_data: &mut D,
    connector_choice: T,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    business_profile: &domain::Profile,
) -> RouterResult<api::ConnectorData>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    // Vault-card proxy flow: no recurring/NTI details, skip the MIT-specific proxy filter
    // and use standard routing eligibility analysis.
    let eligible_connector_data_list = connector_choice
        .get_routable_connectors(state, dimensions, business_profile, payment_data)
        .await?
        .construct_dsl_and_perform_eligibility_analysis(
            state,
            key_store,
            payment_data,
            business_profile,
        )
        .await
        .attach_printable("Failed to fetch eligible connector data for vault card proxy")?;

    let eligible_connector_data = eligible_connector_data_list
        .first()
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable("No eligible connector found for the vault card proxy flow")?;

    Ok(eligible_connector_data.clone())
}

pub async fn set_eligible_connector_for_proxy_in_payment_data<F, D>(
    state: &SessionState,
    business_profile: &domain::Profile,
    key_store: &domain::MerchantKeyStore,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    payment_data: &mut D,
    connector_choice: api::ConnectorChoice,
) -> RouterResult<api::ConnectorData>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    // If there are no recurring details this is a direct vault-card proxy payment
    // (not an MIT flow), so skip the NTI/recurring-based connector filter.
    let is_vault_card_flow = payment_data.get_recurring_details().is_none();

    let eligible_connector_data = match connector_choice {
        api::ConnectorChoice::StraightThrough(straight_through) => {
            if is_vault_card_flow {
                get_eligible_connector_for_vault_card_proxy(
                    state,
                    key_store,
                    payment_data,
                    core_routing::StraightThroughAlgorithmTypeSingle(straight_through),
                    dimensions,
                    business_profile,
                )
                .await?
            } else {
                get_eligible_connector_for_proxy(
                    state,
                    key_store,
                    payment_data,
                    core_routing::StraightThroughAlgorithmTypeSingle(straight_through),
                    dimensions,
                    business_profile,
                )
                .await?
            }
        }
        api::ConnectorChoice::Decide => {
            if is_vault_card_flow {
                get_eligible_connector_for_vault_card_proxy(
                    state,
                    key_store,
                    payment_data,
                    core_routing::DecideConnector,
                    dimensions,
                    business_profile,
                )
                .await?
            } else {
                get_eligible_connector_for_proxy(
                    state,
                    key_store,
                    payment_data,
                    core_routing::DecideConnector,
                    dimensions,
                    business_profile,
                )
                .await?
            }
        }
        api::ConnectorChoice::SessionMultiple(_) => {
            Err(errors::ApiErrorResponse::InternalServerError).attach_printable(
                "Invalid routing rule configured for nti and card details based mit flow",
            )?
        }
    };

    // Set the eligible connector in the attempt
    payment_data
        .set_connector_in_payment_attempt(Some(eligible_connector_data.connector_name.to_string()));

    Ok(eligible_connector_data)
}

pub async fn validate_for_proxy_payment<F, D>(
    state: &SessionState,
    payment_data: &D,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    payment_id: &id_type::PaymentId,
) -> RouterResult<()>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let is_card_limited_details_flow = payment_data
        .get_recurring_details()
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable("Failed to fetch recurring details for mit")?
        .clone()
        .is_card_limited_details_flow();

    let is_mit_with_limited_card_data_enabled = dimensions
        .get_should_enable_mit_with_limited_card_data(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            Some(payment_id),
        )
        .await;

    utils::when(
        is_card_limited_details_flow && !is_mit_with_limited_card_data_enabled,
        || {
            Err(errors::ApiErrorResponse::NotSupported {
                message: "MIT with Limited Card Data".to_string(),
            })
        },
    )?;

    Ok(())
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn perform_routing_for_connector_selection<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    feature_config: &core_utils::FeatureConfig,
    payment_data: &mut D,
    request_straight_through: Option<serde_json::Value>,
    eligible_connectors: Option<&Vec<enums::RoutableConnectors>>,
    mandate_type: Option<api::MandateTransactionType>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    fallback_config: Vec<api_models::routing::RoutableConnectorChoice>,
    backend_input: dsl_inputs::BackendInput,
    customer_preferred_connectors: Option<pii::SecretSerdeValue>,
) -> RouterResult<(ConnectorCallType, bool)>
where
    F: Send + Clone + 'static,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let request_straight_through: Option<api::routing::StraightThroughAlgorithm> =
        request_straight_through
            .map(|val| val.parse_value("RoutingAlgorithm"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid straight through routing rules format")?;

    let mut routing_data = storage::RoutingData {
        routed_through: payment_data.get_payment_attempt().connector.clone(),

        merchant_connector_id: payment_data
            .get_payment_attempt()
            .merchant_connector_id
            .clone(),

        algorithm: request_straight_through.clone(),
        routing_info: payment_data
            .get_payment_attempt()
            .straight_through_algorithm
            .clone()
            .map(|val| val.parse_value("PaymentRoutingInfo"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid straight through algorithm format found in payment attempt")?
            .unwrap_or(storage::PaymentRoutingInfo {
                algorithm: None,
                pre_routing_results: None,
            }),
    };

    let should_use_modular_pm_path = payment_data.get_payment_method_info().is_some_and(|pm| {
        feature_config.should_use_modular_pm_path(
            Some(pm.version),
            pm.compatibility_updated_at,
            Some(pm.last_modified),
        )
    });

    let decided_connector = decide_connector(
        state.clone(),
        processor,
        business_profile,
        payment_data,
        request_straight_through,
        &mut routing_data,
        eligible_connectors,
        mandate_type,
        dimensions,
        fallback_config,
        backend_input,
        should_use_modular_pm_path,
        customer_preferred_connectors,
    )
    .await?;

    let encoded_info = routing_data
        .routing_info
        .encode_to_value()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error serializing payment routing info to serde value")?;

    payment_data.set_connector_in_payment_attempt(routing_data.routed_through);
    payment_data.set_merchant_connector_id_in_attempt(routing_data.merchant_connector_id);
    payment_data.set_straight_through_algorithm_in_payment_attempt(encoded_info);

    Ok(decided_connector)
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn connector_selection<F, D>(
    state: &SessionState,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    payment_data: &mut D,
    mandate_type: Option<api::MandateTransactionType>,
) -> RouterResult<ConnectorCallType>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let mut routing_data = storage::RoutingData {
        routed_through: payment_data.get_payment_attempt().connector.clone(),

        merchant_connector_id: payment_data
            .get_payment_attempt()
            .merchant_connector_id
            .clone(),
        pre_routing_connector_choice: payment_data.get_pre_routing_result().and_then(
            |pre_routing_results| {
                payment_data
                    .get_payment_attempt()
                    .payment_method_subtype
                    .as_ref()
                    .and_then(|subtype| pre_routing_results.get(subtype).cloned())
            },
        ),

        algorithm_requested: payment_data
            .get_payment_intent()
            .routing_algorithm_id
            .clone(),
    };

    let payment_dsl_input = core_routing::PaymentsDslInput::new(
        None,
        payment_data.get_payment_attempt(),
        payment_data.get_payment_intent(),
        payment_data.get_payment_method_data(),
        payment_data.get_address(),
        None,
        payment_data.get_currency(),
    );

    let decided_connector = decide_connector(
        state.clone(),
        platform,
        business_profile,
        &mut routing_data,
        payment_dsl_input,
        mandate_type,
    )
    .await?;

    payment_data.set_connector_in_payment_attempt(routing_data.routed_through);

    payment_data.set_merchant_connector_id_in_attempt(routing_data.merchant_connector_id);

    Ok(decided_connector)
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "v2")]
pub async fn decide_connector(
    state: SessionState,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    routing_data: &mut storage::RoutingData,
    payment_dsl_input: core_routing::PaymentsDslInput<'_>,
    mandate_type: Option<api::MandateTransactionType>,
) -> RouterResult<ConnectorCallType> {
    // If the connector was already decided previously, use the same connector
    // This is in case of flows like payments_sync, payments_cancel where the successive operations
    // with the connector have to be made using the same connector account.

    let predetermined_info_cloned = routing_data
        .routed_through
        .as_ref()
        .zip(routing_data.merchant_connector_id.as_ref())
        .map(|(cn_ref, mci_ref)| (cn_ref.clone(), mci_ref.clone()));

    match (
        predetermined_info_cloned,
        routing_data.pre_routing_connector_choice.as_ref(),
    ) {
        // Condition 1: Connector was already decided previously
        (Some((owned_connector_name, owned_merchant_connector_id)), _) => {
            api::ConnectorData::get_connector_by_name(
                &state.conf.connectors,
                &owned_connector_name,
                api::GetToken::Connector,
                Some(owned_merchant_connector_id.clone()),
            )
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid connector name received in 'routed_through'")
            .map(|connector_data| {
                routing_data.routed_through = Some(owned_connector_name);
                ConnectorCallType::PreDetermined(connector_data.into())
            })
        }
        // Condition 2: Pre-routing connector choice
        (None, Some(routable_connector_choice)) => {
            let routable_connector_list = match routable_connector_choice {
                storage::PreRoutingConnectorChoice::Single(routable_connector) => {
                    vec![routable_connector.clone()]
                }
                storage::PreRoutingConnectorChoice::Multiple(routable_connector_list) => {
                    routable_connector_list.clone()
                }
            };

            routable_connector_list
                .first()
                .ok_or_else(|| {
                    report!(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
                        .attach_printable("No first routable connector in pre_routing_connector_choice")
                })
                .and_then(|first_routable_connector| {
                    routing_data.routed_through = Some(first_routable_connector.connector.to_string());
                    routing_data
                        .merchant_connector_id
                        .clone_from(&first_routable_connector.merchant_connector_id);

                    let pre_routing_connector_data_list_result: RouterResult<Vec<api::ConnectorData>> = routable_connector_list
                        .iter()
                        .map(|connector_choice| {
                            api::ConnectorData::get_connector_by_name(
                                &state.conf.connectors,
                                &connector_choice.connector.to_string(),
                                api::GetToken::Connector,
                                connector_choice.merchant_connector_id.clone(),
                            )
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Invalid connector name received while processing pre_routing_connector_choice")
                        })
                        .collect::<Result<Vec<_>, _>>(); // Collects into RouterResult<Vec<ConnectorData>>

                    pre_routing_connector_data_list_result
                        .and_then(|list| {
                            list.first()
                                .cloned()
                                .ok_or_else(|| {
                                    report!(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
                                        .attach_printable("Empty pre_routing_connector_data_list after mapping")
                                })
                                .map(|first_data| ConnectorCallType::PreDetermined(first_data.into()))
                        })
                })
        }
        (None, None) => {
            route_connector_v2_for_payments(
                &state,
                platform,
                business_profile,
                payment_dsl_input,
                routing_data,
                mandate_type,
            )
            .await
        }
    }
}

/// Returns the global payment-method allowlist shared by preferred-connector reads and writes.
#[cfg(feature = "v1")]
pub async fn preferred_connectors_enabled_payment_method_types(
    state: &SessionState,
) -> Vec<String> {
    let dimensions: crate::core::configs::dimension_state::DimensionsGlobal = Dimensions::new();
    dimensions
        .get_preferred_connectors_enabled_payment_method_types(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await
        .split(',')
        .map(|pmt| pmt.trim().to_string())
        .filter(|pmt| !pmt.is_empty())
        .collect()
}

/// Looks up a profile's connector in the stored preferences for one payment method type.
#[cfg(feature = "v1")]
fn preferred_connector_for_profile(
    value: &serde_json::Value,
    payment_method_type: &str,
    profile_id: &str,
) -> Option<String> {
    value
        .get(payment_method_type)?
        .as_array()?
        .iter()
        .find_map(|entry| entry.get(profile_id)?.as_str().map(str::to_string))
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "v1")]
pub async fn decide_connector<F, D>(
    state: SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_data: &mut D,
    request_straight_through: Option<api::routing::StraightThroughAlgorithm>,
    routing_data: &mut storage::RoutingData,
    eligible_connectors: Option<&Vec<enums::RoutableConnectors>>,
    mandate_type: Option<api::MandateTransactionType>,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    fallback_config: Vec<api_models::routing::RoutableConnectorChoice>,
    backend_input: dsl_inputs::BackendInput,
    is_payment_method_modular_allowed: bool,
    customer_preferred_connectors: Option<pii::SecretSerdeValue>,
) -> RouterResult<(ConnectorCallType, bool)>
where
    F: Send + Clone + 'static,
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    // Pre-determined flow
    // If the connector was already decided previously, use the same connector
    // This is in case of flows like payments_sync, payments_cancel where the successive operations
    // with the connector have to be made using the same connector account.
    let pre_decided_connector = routing::try_get_pre_determined_connector::<F, D>(
        &state.conf.connectors,
        payment_data,
        routing_data,
        business_profile,
    )
    .inspect_err(|err| {
        logger::error!(
            error = ?err,
            "euclid: pre-determined connector resolution failed, continuing with routing"
        );
    })
    .ok()
    .flatten()
    .map(|connector| (connector, false))
    .or(
        // Check if pre_routing connector is present
        routing::try_pre_routing_connectors::<F, D>(
            &state,
            processor,
            business_profile,
            payment_data,
            routing_data,
            dimensions,
        )
        .await
        .inspect_err(|err| {
            logger::error!(
                error = ?err,
                "euclid: pre-routing connector resolution failed, continuing with routing"
            );
        })
        .ok()
        .flatten()
        .map(|connector| {
            (
                connector,
                request_straight_through.is_none() && routing_data.routing_info.algorithm.is_none(),
            )
        }),
    );

    if let Some(connector) = pre_decided_connector {
        return Ok(connector);
    }

    let enabled_payment_method_types =
        preferred_connectors_enabled_payment_method_types(&state).await;
    let preferred_connector = payment_data
        .get_payment_attempt()
        .payment_method_type
        .map(|payment_method_type| payment_method_type.to_string())
        .filter(|payment_method_type| enabled_payment_method_types.contains(payment_method_type))
        .and_then(|payment_method_type| {
            let profile_id = business_profile.get_id().get_string_repr();
            customer_preferred_connectors.as_ref().and_then(|value| {
                preferred_connector_for_profile(value.peek(), &payment_method_type, profile_id)
            })
        });

    let transaction_data = core_routing::PaymentsDslInput::new(
        payment_data.get_setup_mandate(),
        payment_data.get_payment_attempt(),
        payment_data.get_payment_intent(),
        payment_data.get_payment_method_data(),
        payment_data.get_address(),
        payment_data.get_recurring_details(),
        payment_data.get_currency(),
    );

    // Straight through routing block
    let request_straight_through_routing_stage =
        request_straight_through.map(|algo| StraightThroughRoutingStage {
            algorithm: Arc::new(algo),
        });

    let algorithmic_straight_through_routing_stage = routing_data
        .routing_info
        .algorithm
        .as_ref()
        .map(|algo| StraightThroughRoutingStage {
            algorithm: Arc::new(algo.clone()),
        });

    let straight_through_routing_stage =
        request_straight_through_routing_stage.or(algorithmic_straight_through_routing_stage);

    let creds_identifier = payment_data.get_creds_identifier();
    let txn = TransactionData::Payment(transaction_data.clone());
    let txn_data = transaction_data.clone();
    let fallback = fallback_config.clone();
    let fallback_outcome = (
        fallback.clone(),
        common_enums::RoutingApproach::DefaultFallback,
        true,
    );

    let has_straight_through_routing = straight_through_routing_stage.is_some();
    let straight_through_outcome = if let Some(stage) = straight_through_routing_stage {
        stage
            .route(StraightThroughRoutingInput { creds_identifier })
            .await
            .inspect_err(|err| {
                logger::error!(error=?err, "straight-through routing failed");
            })
            .ok()
            .map(|out| {
                (
                    out.connectors.connectors,
                    stage.routing_approach(),
                    out.check_eligibility,
                )
            })
    } else {
        None
    };

    let needs_mca_eligibility = straight_through_outcome
        .as_ref()
        .map(|(_, _, requires_eligibility)| *requires_eligibility)
        .unwrap_or(true);
    let active_mca_ids = if needs_mca_eligibility {
        Some(
            routing::get_active_merchant_connector_accounts(
                &state,
                processor.get_key_store(),
                business_profile.get_id(),
            )
            .await
            .map(|accounts| accounts.get_ids()),
        )
    } else {
        None
    };

    let routing_outcome = if has_straight_through_routing {
        straight_through_outcome
    } else {
        let outcome = static_dynamic_routing_v1_for_payments(
            &state,
            processor.get_key_store(),
            dimensions,
            business_profile,
            txn_data,
            backend_input,
            fallback,
            preferred_connector,
            active_mca_ids
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
        )
        .await
        .inspect_err(|err| {
            logger::error!(error=?err, "static/dynamic routing failed");
        })
        .ok()
        .map(|out| {
            (
                out.connectors,
                out.routing_approach,
                out.requires_eligibility,
            )
        });
        outcome
    };

    let (connectors, routing_approach, requires_eligibility) =
        routing_outcome.unwrap_or(fallback_outcome);

    let final_connectors = match active_mca_ids {
        Some(ids_result) if requires_eligibility => {
            let eligibility_result = match ids_result {
                Ok(ids) => {
                    routing::perform_eligibility_analysis_with_fallback(
                        &state,
                        processor.get_key_store(),
                        connectors.clone(),
                        &txn,
                        eligible_connectors.cloned(),
                        business_profile,
                        Some(&ids),
                    )
                    .await
                }
                Err(error) => {
                    let fallback = routing::get_eligibility_fallback_config(
                        &state,
                        &txn,
                        eligible_connectors.cloned(),
                        business_profile,
                    )
                    .await;
                    logger::error!(
                        error = ?error,
                        profile_id = %business_profile.get_id().get_string_repr(),
                        eligibility_bypassed = true,
                        fallback_connectors = ?fallback.as_ref().ok().map(|connectors| core_routing::format_connectors_for_logging(connectors)),
                        "euclid_routing: failed to fetch active merchant connector accounts; degrading to fallback config"
                    );
                    fallback
                }
            };
            eligibility_result
                .inspect_err(|err| {
                    logger::error!(
                        error = ?err,
                        profile_id = %business_profile.get_id().get_string_repr(),
                        eligibility_bypassed = true,
                        fallback_connectors = ?core_routing::format_connectors_for_logging(&fallback_config),
                        "euclid: eligibility analysis failed, using fallback connectors"
                    );
                })
                .unwrap_or_else(|_| fallback_config.clone())
        }
        _ => connectors,
    };

    core_routing::log_connectors("eligibility", &final_connectors);

    let connector_data = final_connectors
        .into_iter()
        .map(|conn| {
            api::ConnectorData::get_connector_by_name(
                &state.conf.connectors,
                &conn.connector.to_string(),
                api::GetToken::Connector,
                conn.merchant_connector_id,
            )
            .map(|connector_data| connector_data.into())
        })
        .collect::<CustomResult<Vec<_>, _>>()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("euclid: Invalid connector name received")?;

    payment_data.set_routing_approach_in_attempt(Some(routing_approach));

    plan_payment_execution_after_routing(
        &state,
        payment_data,
        routing_data,
        connector_data,
        mandate_type,
        is_payment_method_modular_allowed,
        business_profile.is_connector_agnostic_mit_enabled,
        business_profile.is_network_tokenization_enabled,
    )
    .await
    .map(|connector| (connector, false))
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn plan_payment_execution_after_routing<F: Clone, D>(
    state: &SessionState,
    payment_data: &mut D,
    routing_data: &mut storage::RoutingData,
    mut connectors: Vec<api::ConnectorRoutingData>,
    mandate_type: Option<api::MandateTransactionType>,
    is_payment_method_modular_allowed: bool,
    is_connector_agnostic_mit_enabled: Option<bool>,
    is_network_tokenization_enabled: bool,
) -> RouterResult<ConnectorCallType>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let has_token_data = payment_data.get_token_data().is_some();
    let is_volatile_payment_method = payment_data
        .get_payment_method_info()
        .is_some_and(domain::PaymentMethod::is_pm_volatile);
    let is_token_data_present =
        has_token_data || (is_payment_method_modular_allowed && !is_volatile_payment_method);

    match (
        payment_data.get_payment_intent().setup_future_usage,
        is_token_data_present,
        payment_data.get_recurring_details().as_ref(),
        payment_data.get_payment_intent().off_session,
        mandate_type,
    ) {
        (
            Some(storage_enums::FutureUsage::OffSession),
            true,
            None,
            None,
            Some(api::MandateTransactionType::RecurringMandateTransaction),
        )
        | (
            None,
            _, // `false` for legacy and `true` for non modular merchants
            Some(RecurringDetails::PaymentMethodId(_)),
            Some(true),
            Some(api::MandateTransactionType::RecurringMandateTransaction),
        )
        | (None, true, None, Some(true), _) => {
            route_token_based_mandate_payment(
                state,
                payment_data,
                routing_data,
                connectors,
                is_payment_method_modular_allowed,
                is_connector_agnostic_mit_enabled,
                is_network_tokenization_enabled,
            )
            .await
        }
        (
            None,
            _, // `false` for legacy and `true` for non modular merchants
            Some(RecurringDetails::ProcessorPaymentToken(_token)),
            Some(true),
            Some(api::MandateTransactionType::RecurringMandateTransaction),
        ) => {
            if let Some(connector) = connectors.first() {
                let connector = &connector.connector_data;
                routing_data.routed_through = Some(connector.connector_name.clone().to_string());
                routing_data
                    .merchant_connector_id
                    .clone_from(&connector.merchant_connector_id);
                Ok(ConnectorCallType::PreDetermined(
                    api::ConnectorData {
                        connector: connector.connector.clone(),
                        connector_name: connector.connector_name,
                        get_token: connector.get_token.clone(),
                        merchant_connector_id: connector.merchant_connector_id.clone(),
                    }
                    .into(),
                ))
            } else {
                logger::error!(
                    "euclid_routing: no eligible connector found for the ppt_mandate payment"
                );
                Err(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration.into())
            }
        }
        _ => {
            // Saved wallets require a connector mandate even when off_session is not set.
            // Modular PayPal uses the fetched PM's mandate details without legacy token data.
            let is_saved_paypal_payment = has_token_data
                && payment_data.get_payment_attempt().payment_method
                    == Some(storage_enums::PaymentMethod::Wallet)
                && payment_data.get_payment_attempt().payment_method_type
                    == Some(storage_enums::PaymentMethodType::Paypal);
            if is_saved_paypal_payment {
                logger::debug!(
                    "euclid_routing: connector mandate routing selected for saved wallet payment"
                );
                route_token_based_mandate_payment(
                    state,
                    payment_data,
                    routing_data,
                    connectors,
                    is_payment_method_modular_allowed,
                    is_connector_agnostic_mit_enabled,
                    is_network_tokenization_enabled,
                )
                .await
            } else {
                if payment_data.is_saved_card_cit() {
                    use hyperswitch_interfaces::api::SavedCardCitCredential;

                    let references = payment_data
                        .get_payment_method_info()
                        .get_required_value("payment_method_info")?
                        .get_common_mandate_reference()
                        .change_context(errors::ApiErrorResponse::InternalServerError)?;
                    connectors.retain(|route| {
                        let connector = &route.connector_data;
                        match connector.connector.saved_card_cit_credential() {
                            Some(SavedCardCitCredential::ProcessorToken) => {
                                connector.merchant_connector_id.as_ref().is_none_or(|id| {
                                    references
                                        .payments
                                        .as_ref()
                                        .and_then(|p| p.active_for_account(id))
                                        .is_some()
                                })
                            }
                            Some(
                                SavedCardCitCredential::Card | SavedCardCitCredential::NetworkToken,
                            ) => true,
                            None => false,
                        }
                    });
                } else {
                    helpers::override_setup_feature_usage(state, payment_data).await?;
                }

                let first_choice = connectors
                    .first()
                    .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
                    .attach_printable("no eligible connector found for payment")?
                    .clone();

                routing_data.routed_through =
                    Some(first_choice.connector_data.connector_name.to_string());

                routing_data.merchant_connector_id =
                    first_choice.connector_data.merchant_connector_id;

                Ok(ConnectorCallType::Retryable(connectors))
            }
        }
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
async fn route_token_based_mandate_payment<F: Clone, D>(
    state: &SessionState,
    payment_data: &mut D,
    routing_data: &mut storage::RoutingData,
    connectors: Vec<api::ConnectorRoutingData>,
    is_payment_method_modular_allowed: bool,
    is_connector_agnostic_mit_enabled: Option<bool>,
    is_network_tokenization_enabled: bool,
) -> RouterResult<ConnectorCallType>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    if payment_data.get_token_data().is_none() {
        logger::debug!("euclid_routing: modular fallback token-MIT path selected");
    }
    logger::debug!("euclid_routing: performing routing for token-based MIT flow");
    let payment_method_info = payment_data
        .get_payment_method_info()
        .get_required_value("payment_method_info")?
        .clone();
    let payment_method_data = payment_data.get_payment_method_data().cloned();
    let retryable_connectors = join_all(connectors.into_iter().map(|connector_routing_data| {
        let payment_method = payment_method_info.clone();
        let payment_method_data = payment_method_data.clone();
        async move {
            let action_types = get_all_action_types(
                state,
                is_payment_method_modular_allowed,
                is_connector_agnostic_mit_enabled,
                is_network_tokenization_enabled,
                &payment_method.clone(),
                payment_method_data.as_ref(),
                connector_routing_data.connector_data.clone(),
            )
            .await;

            action_types
                .into_iter()
                .map(|action_type| api::ConnectorRoutingData {
                    connector_data: connector_routing_data.connector_data.clone(),
                    action_type: Some(action_type),
                    network: connector_routing_data.network.clone(),
                })
                .collect::<Vec<_>>()
        }
    }))
    .await
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();

    let chosen_connector_routing_data = retryable_connectors
        .first()
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable("no eligible connector found for token-based MIT payment")?;

    let mandate_reference_id = get_mandate_reference_id(
        chosen_connector_routing_data.action_type.clone(),
        chosen_connector_routing_data.clone(),
        payment_data,
        &payment_method_info,
        &state.conf.mandates.cross_currency_mit_supported_connectors,
        &state.conf.pm_filters,
    )?;

    routing_data.routed_through = Some(
        chosen_connector_routing_data
            .connector_data
            .connector_name
            .to_string(),
    );

    routing_data.merchant_connector_id.clone_from(
        &chosen_connector_routing_data
            .connector_data
            .merchant_connector_id,
    );

    payment_data.set_mandate_id(mandates::MandateIds {
        mandate_id: None,
        mandate_reference_id,
    });
    Ok(ConnectorCallType::Retryable(retryable_connectors))
}

#[cfg(feature = "v1")]
pub fn get_mandate_reference_id<F: Clone, D>(
    action_type: Option<ActionType>,
    connector_routing_data: api::ConnectorRoutingData,
    payment_data: &mut D,
    payment_method_info: &domain::PaymentMethod,
    cross_currency_mit_supported_connectors: &CrossCurrencyMitSupportedConnectors,
    pm_filters: &ConnectorFilters,
) -> RouterResult<Option<mandates::MandateReferenceId>>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let mandate_reference_id = match action_type {
        Some(ActionType::NetworkTokenWithNetworkTransactionId(network_token_data)) => {
            logger::info!("using network token with network_transaction_id for MIT flow");

            Some(mandates::MandateReferenceId::NetworkTokenWithNTI(
                network_token_data.into(),
            ))
        }
        Some(ActionType::WalletWithNetworkTransactionId(wallet_with_nti_ref)) => {
            logger::info!(
                "using saved decrypted wallet token with network_transaction_id for MIT flow"
            );

            Some(mandates::MandateReferenceId::NetworkMandateId(
                wallet_with_nti_ref.into(),
            ))
        }
        Some(ActionType::CardWithNetworkTransactionId(card_with_nti_ref)) => {
            logger::info!("using card with network_transaction_id for MIT flow");

            Some(mandates::MandateReferenceId::NetworkMandateId(
                card_with_nti_ref.into(),
            ))
        }
        Some(ActionType::ConnectorMandate(connector_mandate_details)) => {
            logger::info!("using connector_mandate_id for MIT flow");
            let merchant_connector_id = connector_routing_data
                .connector_data
                .merchant_connector_id
                .as_ref()
                .ok_or_else(|| {
                    report!(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
                        .attach_printable("No eligible connector found for token-based MIT flow: no connector mandate details")
                })?;

            let mandate_reference_record = connector_mandate_details
                .get(merchant_connector_id)
                .ok_or_else(|| {
                    report!(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
                        .attach_printable("No mandate record found for merchant connector ID")
                })?;

            validate_connector_mandate_status_for_mit(
                &connector_routing_data.connector_data,
                mandate_reference_record,
                hyperswitch_interfaces::api::CurrentFlowInfo::ConnectorMandateRevoke {
                    payment_method_type: mandate_reference_record.payment_method_type,
                    payment_method_id: Some(payment_method_info.get_id().clone()),
                },
            )?;

            helpers::validate_connector_mandate_currency(
                cross_currency_mit_supported_connectors,
                pm_filters,
                connector_routing_data.connector_data.connector_name,
                payment_data
                    .get_payment_attempt()
                    .payment_method_type
                    .or(payment_method_info.get_payment_method_subtype()),
                mandate_reference_record.original_payment_authorized_currency,
                payment_data.get_currency(),
            )?;

            payment_data.set_recurring_mandate_payment_data(mandate_reference_record.into());

            Some(mandates::MandateReferenceId::ConnectorMandateId(
                mandates::ConnectorMandateReferenceId::new(
                    Some(mandate_reference_record.connector_mandate_id.clone()),
                    Some(payment_method_info.get_id().clone()),
                    None,
                    mandate_reference_record.mandate_metadata.clone(),
                    mandate_reference_record
                        .connector_mandate_request_reference_id
                        .clone(),
                    None,
                ),
            ))
        }
        None => None,
    };
    Ok(mandate_reference_id)
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn decide_connector_for_normal_or_recurring_payment<F: Clone, D>(
    state: &SessionState,
    payment_data: &mut D,
    routing_data: &mut storage::RoutingData,
    connectors: Vec<api::ConnectorRoutingData>,
    is_connector_agnostic_mit_enabled: Option<bool>,
    payment_method_info: &domain::PaymentMethod,
) -> RouterResult<ConnectorCallType>
where
    D: OperationSessionGetters<F> + OperationSessionSetters<F> + Send + Sync + Clone,
{
    let connector_common_mandate_details = payment_method_info
        .get_common_mandate_reference()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get the common mandate reference")?;

    let connector_mandate_details = connector_common_mandate_details.payments.clone();

    let mut connector_choice = None;

    for connector_info in connectors {
        let connector_data = connector_info.connector_data;
        let merchant_connector_id = connector_data
            .merchant_connector_id
            .as_ref()
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to find the merchant connector id")?;
        if connector_mandate_details
            .clone()
            .map(|connector_mandate_details| {
                connector_mandate_details.contains_key(merchant_connector_id)
            })
            .unwrap_or(false)
        {
            logger::info!("euclid_routing: using connector_mandate_id for MIT flow");
            if let Some(merchant_connector_id) = connector_data.merchant_connector_id.as_ref() {
                if let Some(mandate_reference_record) = connector_mandate_details.clone()
                        .get_required_value("connector_mandate_details")
                            .change_context(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
                            .attach_printable("no eligible connector found for token-based MIT flow since there were no connector mandate details")?
                            .get(merchant_connector_id)
                        {
                            validate_connector_mandate_status_for_mit(
                                &connector_data,
                                mandate_reference_record,
                                hyperswitch_interfaces::api::CurrentFlowInfo::ConnectorMandateRevoke {
                                    payment_method_type: mandate_reference_record.payment_method_type,
                                    payment_method_id: Some(payment_method_info.get_id().clone()),
                                },
                            )?;

                            helpers::validate_connector_mandate_currency(
                                &state.conf.mandates.cross_currency_mit_supported_connectors,
                                &state.conf.pm_filters,
                                connector_data.connector_name,
                                payment_data.get_payment_attempt().payment_method_type
                                    .or(payment_method_info.get_payment_method_subtype()),
                                mandate_reference_record.original_payment_authorized_currency,
                                payment_data.get_currency(),
                            )?;
                            let mandate_reference_id = Some(mandates::MandateReferenceId::ConnectorMandateId(
                                mandates::ConnectorMandateReferenceId::new(
                                    Some(mandate_reference_record.connector_mandate_id.clone()),
                                    Some(payment_method_info.get_id().clone()),
                                    // update_history
                                    None,
                                    mandate_reference_record.mandate_metadata.clone(),
                                    mandate_reference_record.connector_mandate_request_reference_id.clone(),
                                    None
                                )
                            ));
                            payment_data.set_recurring_mandate_payment_data(
                                mandate_reference_record.into(),
                            );
                            connector_choice = Some((connector_data, mandate_reference_id.clone()));
                            break;
                        }
            }
        } else if is_network_transaction_id_flow(
            state,
            is_connector_agnostic_mit_enabled,
            connector_data.connector_name,
            payment_method_info,
        ) {
            logger::info!("using network_transaction_id for MIT flow");
            let network_transaction_id = payment_method_info
                .network_transaction_id
                .as_ref()
                .ok_or(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to fetch the network transaction id")?;
            let transaction_link_id = payment_method_info.network_transaction_link_id.clone();

            let mandate_reference_id = Some(mandates::MandateReferenceId::NetworkMandateId(
                CardWithNTIRef {
                    network_transaction_id: network_transaction_id.to_string(),
                    transaction_link_id,
                }
                .into(),
            ));

            connector_choice = Some((connector_data, mandate_reference_id.clone()));
            break;
        } else {
            continue;
        }
    }

    let (chosen_connector_data, mandate_reference_id) = connector_choice
        .get_required_value("connector_choice")
        .change_context(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable("no eligible connector found for token-based MIT payment")?;

    routing_data.routed_through = Some(chosen_connector_data.connector_name.to_string());

    routing_data
        .merchant_connector_id
        .clone_from(&chosen_connector_data.merchant_connector_id);

    payment_data.set_mandate_id(mandates::MandateIds {
        mandate_id: None,
        mandate_reference_id,
    });

    Ok(ConnectorCallType::PreDetermined(
        chosen_connector_data.into(),
    ))
}

#[cfg(feature = "v1")]
fn validate_connector_mandate_status_for_mit(
    connector_data: &api::ConnectorData,
    mandate_reference_record: &mandates::PaymentsMandateReferenceRecord,
    current_flow: hyperswitch_interfaces::api::CurrentFlowInfo,
) -> RouterResult<()> {
    match mandate_reference_record.connector_mandate_status {
        Some(mandate_status)
            if !connector_data
                .connector
                .should_allow_mit(mandate_status, current_flow)
                .unwrap_or(true) =>
        {
            Err(report!(errors::ApiErrorResponse::MandateValidationFailed {
                reason: format!("connector mandate is {mandate_status}"),
            }))
        }
        _ => Ok(()),
    }
}

pub fn filter_ntid_supported_connectors(
    connectors: Vec<api::ConnectorRoutingData>,
    ntid_supported_connectors: &HashSet<enums::Connector>,
) -> Vec<api::ConnectorRoutingData> {
    connectors
        .into_iter()
        .filter(|data| ntid_supported_connectors.contains(&data.connector_data.connector_name))
        .collect()
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, Eq, PartialEq)]
pub struct NetworkTokenExpiry {
    pub token_exp_month: Option<Secret<String>>,
    pub token_exp_year: Option<Secret<String>>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, Eq, PartialEq)]
pub struct NTWithNTIRef {
    pub network_transaction_id: String,
    pub transaction_link_id: Option<String>,
    pub token_exp_month: Option<Secret<String>>,
    pub token_exp_year: Option<Secret<String>>,
}

impl From<NTWithNTIRef> for mandates::NetworkTokenWithNTIRef {
    fn from(network_token_data: NTWithNTIRef) -> Self {
        Self {
            network_transaction_id: network_token_data.network_transaction_id,
            transaction_link_id: network_token_data.transaction_link_id,
            token_exp_month: network_token_data.token_exp_month,
            token_exp_year: network_token_data.token_exp_year,
        }
    }
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, Eq, PartialEq)]
pub struct CardWithNTIRef {
    pub network_transaction_id: String,
    pub transaction_link_id: Option<String>,
}

impl From<CardWithNTIRef> for mandates::NetworkMandateIdRef {
    fn from(card_data: CardWithNTIRef) -> Self {
        Self {
            network_transaction_id: card_data.network_transaction_id,
            transaction_link_id: card_data.transaction_link_id,
        }
    }
}

// This represents the recurring details of a connector which will be used for retries
#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub enum ActionType {
    NetworkTokenWithNetworkTransactionId(NTWithNTIRef),
    CardWithNetworkTransactionId(CardWithNTIRef),
    /// A saved Apple Pay or Google Pay wallet whose decrypted token is in the locker, sent with the
    /// network transaction id of the original payment.
    WalletWithNetworkTransactionId(CardWithNTIRef),
    #[cfg(feature = "v1")]
    ConnectorMandate(mandates::PaymentsMandateReference),
}

pub fn filter_network_tokenization_supported_connectors(
    connectors: Vec<api::ConnectorRoutingData>,
    network_tokenization_supported_connectors: &HashSet<enums::Connector>,
) -> Vec<api::ConnectorRoutingData> {
    connectors
        .into_iter()
        .filter(|data| {
            network_tokenization_supported_connectors.contains(&data.connector_data.connector_name)
        })
        .collect()
}

#[cfg(feature = "v1")]
#[derive(Default)]
pub struct ActionTypesBuilder {
    action_types: Vec<ActionType>,
}

#[cfg(feature = "v1")]
impl ActionTypesBuilder {
    pub fn new() -> Self {
        Self {
            action_types: Vec::new(),
        }
    }

    pub fn with_mandate_flow(
        mut self,
        is_mandate_flow: bool,
        connector_mandate_details: Option<mandates::PaymentsMandateReference>,
    ) -> Self {
        if is_mandate_flow {
            self.action_types.extend(
                connector_mandate_details
                    .map(|details| ActionType::ConnectorMandate(details.to_owned())),
            );
        }
        self
    }

    pub async fn with_network_tokenization(
        mut self,
        state: &SessionState,
        is_network_token_with_ntid_flow: IsNtWithNtiFlow,
        is_nt_with_ntid_supported_connector: bool,
        payment_method_info: &domain::PaymentMethod,
        payment_method_data: Option<&domain::PaymentMethodData>,
    ) -> Self {
        match is_network_token_with_ntid_flow {
            IsNtWithNtiFlow::NtWithNtiSupported(card_with_nti_ref)
                if is_nt_with_ntid_supported_connector =>
            {
                match payment_method_data {
                    Some(domain::PaymentMethodData::CardWithNetworkTokenDetails(
                        card_with_network_token_details,
                    )) => {
                        self.action_types
                            .push(ActionType::NetworkTokenWithNetworkTransactionId(
                                NTWithNTIRef {
                                    token_exp_month: Some(
                                        card_with_network_token_details
                                            .network_token_details
                                            .token_exp_month
                                            .clone(),
                                    ),
                                    token_exp_year: Some(
                                        card_with_network_token_details
                                            .network_token_details
                                            .token_exp_year
                                            .clone(),
                                    ),
                                    network_transaction_id: card_with_nti_ref
                                        .network_transaction_id
                                        .clone(),
                                    transaction_link_id: card_with_nti_ref
                                        .transaction_link_id
                                        .clone(),
                                },
                            ));
                    }
                    _ => {
                        self.action_types.extend(
                            network_tokenization::do_status_check_for_network_token(
                                state,
                                payment_method_info,
                            )
                            .await
                            .inspect_err(|e| {
                                logger::error!("Status check for network token failed: {:?}", e)
                            })
                            .ok()
                            .map(
                                |(token_exp_month, token_exp_year)| {
                                    ActionType::NetworkTokenWithNetworkTransactionId(NTWithNTIRef {
                                        token_exp_month,
                                        token_exp_year,
                                        network_transaction_id: card_with_nti_ref
                                            .network_transaction_id
                                            .clone(),
                                        transaction_link_id: card_with_nti_ref
                                            .transaction_link_id
                                            .clone(),
                                    })
                                },
                            ),
                        );
                    }
                }
            }
            _ => (),
        }
        self
    }

    pub fn with_wallet_network_transaction_id(
        mut self,
        is_wallet_with_ntid_flow: bool,
        payment_method_info: &domain::PaymentMethod,
    ) -> Self {
        if is_wallet_with_ntid_flow {
            self.action_types
                .extend(
                    payment_method_info
                        .network_transaction_id
                        .as_ref()
                        .map(|ntid| {
                            ActionType::WalletWithNetworkTransactionId(CardWithNTIRef {
                                network_transaction_id: ntid.clone(),
                                transaction_link_id: payment_method_info
                                    .network_transaction_link_id
                                    .clone(),
                            })
                        }),
                );
        }
        self
    }

    pub fn with_card_network_transaction_id(
        mut self,
        is_card_with_ntid_flow: bool,
        payment_method_info: &domain::PaymentMethod,
    ) -> Self {
        if is_card_with_ntid_flow {
            self.action_types
                .extend(
                    payment_method_info
                        .network_transaction_id
                        .as_ref()
                        .map(|ntid| {
                            ActionType::CardWithNetworkTransactionId(CardWithNTIRef {
                                network_transaction_id: ntid.clone(),
                                transaction_link_id: payment_method_info
                                    .network_transaction_link_id
                                    .clone(),
                            })
                        }),
                );
        }
        self
    }

    pub fn build(self) -> Vec<ActionType> {
        self.action_types
    }
}

#[cfg(feature = "v1")]
pub async fn get_all_action_types(
    state: &SessionState,
    is_payment_method_modular_allowed: bool,
    is_connector_agnostic_mit_enabled: Option<bool>,
    is_network_tokenization_enabled: bool,
    payment_method_info: &domain::PaymentMethod,
    payment_method_data: Option<&domain::PaymentMethodData>,
    connector: api::ConnectorData,
) -> Vec<ActionType> {
    let merchant_connector_id = connector.merchant_connector_id.as_ref();

    //fetch connectors that support ntid flow
    let ntid_supported_connectors = &state
        .conf
        .network_transaction_id_supported_connectors
        .connector_list;

    //fetch connectors that support network tokenization flow
    let network_tokenization_supported_connectors = &state
        .conf
        .network_tokenization_supported_connectors
        .connector_list;

    let is_network_token_with_ntid_flow = is_network_token_with_network_transaction_id_flow(
        is_payment_method_modular_allowed,
        is_connector_agnostic_mit_enabled,
        is_network_tokenization_enabled,
        payment_method_info,
        payment_method_data,
    );
    let is_card_with_ntid_flow = is_network_transaction_id_flow(
        state,
        is_connector_agnostic_mit_enabled,
        connector.connector_name,
        payment_method_info,
    );
    let is_wallet_with_ntid_flow = is_wallet_network_transaction_id_flow(
        state,
        is_payment_method_modular_allowed,
        is_connector_agnostic_mit_enabled,
        connector.connector_name,
        payment_method_info,
        payment_method_data,
    );
    let payments_mandate_reference = payment_method_info
        .get_common_mandate_reference()
        .map_err(|err| {
            logger::warn!("Error getting connector mandate details: {:?}", err);
            err
        })
        .ok()
        .and_then(|details| details.payments);

    let is_mandate_flow = payments_mandate_reference
        .clone()
        .zip(merchant_connector_id)
        .map(|(details, merchant_connector_id)| details.contains_key(merchant_connector_id))
        .unwrap_or(false);

    let is_nt_with_ntid_supported_connector = ntid_supported_connectors
        .contains(&connector.connector_name)
        && network_tokenization_supported_connectors.contains(&connector.connector_name);

    ActionTypesBuilder::new()
        .with_mandate_flow(is_mandate_flow, payments_mandate_reference)
        .with_network_tokenization(
            state,
            is_network_token_with_ntid_flow,
            is_nt_with_ntid_supported_connector,
            payment_method_info,
            payment_method_data,
        )
        .await
        .with_card_network_transaction_id(is_card_with_ntid_flow, payment_method_info)
        .with_wallet_network_transaction_id(is_wallet_with_ntid_flow, payment_method_info)
        .build()
}

pub fn is_network_transaction_id_flow(
    state: &SessionState,
    is_connector_agnostic_mit_enabled: Option<bool>,
    connector: enums::Connector,
    payment_method_info: &domain::PaymentMethod,
) -> bool {
    let ntid_supported_connectors = &state
        .conf
        .network_transaction_id_supported_connectors
        .connector_list;

    is_connector_agnostic_mit_enabled == Some(true)
        && payment_method_info.get_payment_method_type() == Some(storage_enums::PaymentMethod::Card)
        && ntid_supported_connectors.contains(&connector)
        && payment_method_info.network_transaction_id.is_some()
}

/// Whether a saved Apple Pay or Google Pay wallet can be charged on this connector with its
/// decrypted token (DPAN) and the network transaction id of the original payment. On the legacy
/// payment method path the decrypted token is in the locker; on the modular path it is in the
/// payment method data fetched from the payment method service.
#[cfg(feature = "v1")]
pub fn is_wallet_network_transaction_id_flow(
    state: &SessionState,
    is_payment_method_modular_allowed: bool,
    is_connector_agnostic_mit_enabled: Option<bool>,
    connector: enums::Connector,
    payment_method_info: &domain::PaymentMethod,
    payment_method_data: Option<&domain::PaymentMethodData>,
) -> bool {
    let ntid_wallet_supported_connectors = &state
        .conf
        .network_transaction_id_supported_connectors
        .wallet_connector_list;
    let is_modular_payment_method = core_utils::FeatureConfig {
        is_payment_method_modular_allowed,
    }
    .should_use_modular_pm_path(
        Some(payment_method_info.version),
        payment_method_info.compatibility_updated_at,
        Some(payment_method_info.last_modified),
    );
    let has_saved_decrypted_wallet_token = if is_modular_payment_method {
        matches!(
            payment_method_data,
            Some(domain::PaymentMethodData::Wallet(wallet_data))
                if domain::DecryptedWalletTokenDetailsForNetworkTransactionId::from_decrypted_wallet_data(
                    wallet_data,
                )
                .is_some()
        )
    } else {
        payment_method_info.has_saved_decrypted_wallet_token()
    };

    is_connector_agnostic_mit_enabled == Some(true)
        && has_saved_decrypted_wallet_token
        && ntid_wallet_supported_connectors.contains(&connector)
        && payment_method_info.network_transaction_id.is_some()
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, Eq, PartialEq)]
pub enum IsNtWithNtiFlow {
    NtWithNtiSupported(CardWithNTIRef), //Network token with Network transaction id + TLID supported flow
    NTWithNTINotSupported,              //Network token with Network transaction id not supported
}

pub fn is_network_token_with_network_transaction_id_flow(
    is_payment_method_modular_allowed: bool,
    is_connector_agnostic_mit_enabled: Option<bool>,
    is_network_tokenization_enabled: bool,
    payment_method_info: &domain::PaymentMethod,
    payment_method_data: Option<&domain::PaymentMethodData>,
) -> IsNtWithNtiFlow {
    match (
        is_connector_agnostic_mit_enabled,
        is_network_tokenization_enabled,
        payment_method_info.get_payment_method_type(),
        payment_method_info.network_transaction_id.clone(),
        payment_method_info.network_transaction_link_id.clone(),
        payment_method_info.network_token_locker_id.is_some(),
        payment_method_info
            .network_token_requestor_reference_id
            .is_some(),
        is_payment_method_modular_allowed,
        payment_method_data,
    ) {
        (
            Some(true),
            true,
            Some(storage_enums::PaymentMethod::Card),
            Some(network_transaction_id),
            transaction_link_id,
            true,
            true,
            _,
            _,
        ) => IsNtWithNtiFlow::NtWithNtiSupported(CardWithNTIRef {
            network_transaction_id,
            transaction_link_id,
        }),
        (
            Some(true),
            true,
            Some(storage_enums::PaymentMethod::Card),
            Some(network_transaction_id),
            transaction_link_id,
            _,
            _,
            true,
            Some(domain::PaymentMethodData::CardWithNetworkTokenDetails(_)),
        ) => IsNtWithNtiFlow::NtWithNtiSupported(CardWithNTIRef {
            network_transaction_id,
            transaction_link_id,
        }),
        _ => IsNtWithNtiFlow::NTWithNTINotSupported,
    }
}

pub fn should_add_task_to_process_tracker<F: Clone, D: OperationSessionGetters<F>>(
    payment_data: &D,
) -> bool {
    let connector = payment_data.get_payment_attempt().connector.as_deref();

    !matches!(
        (
            payment_data.get_payment_attempt().get_payment_method(),
            connector
        ),
        (
            Some(storage_enums::PaymentMethod::BankTransfer),
            Some("stripe")
        )
    )
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn perform_session_token_routing<F, D>(
    state: SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_data: &mut D,
    connectors: api::SessionConnectorDatas,
    fallback_config: Vec<api_models::routing::RoutableConnectorChoice>,
    mut backend_input: dsl_inputs::BackendInput,
    transaction_type: enums::TransactionType,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
) -> RouterResult<api::SessionConnectorDatas>
where
    F: Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    let chosen = connectors.apply_filter_for_session_routing();

    // Degrade to an empty active set on a transient MCA fetch error, with an explicit
    // log, instead of returning a client-facing error for an infra failure. Note the
    // empty set filters out every MCA-carrying choice, so a warm-cache request yields no
    // session tokens and a cold-cache refresh can still hard-error.
    let active_mca_ids = routing::get_active_mca_ids_for_session(
        &state,
        processor.get_key_store(),
        business_profile.get_id(),
    )
    .await;

    let session_input = routing::SessionRoutingInput {
        state: &state,
        business_profile,
        key_store: processor.get_key_store(),
        merchant_account: processor.get_account(),
        transaction_type: &transaction_type,
        chosen: &chosen,
        active_mca_ids: &active_mca_ids,
        default_config: &fallback_config,
        backend_input: &mut backend_input,
        dimensions,
        payment_id: payment_data
            .get_payment_intent()
            .payment_id
            .get_string_repr()
            .to_string(),
    };

    let routing_algorithm: routing::MerchantAccountRoutingAlgorithm = business_profile
        .routing_algorithm
        .clone()
        .map(|val| val.parse_value("MerchantAccountRoutingAlgorithm"))
        .transpose()
        .inspect_err(|err| {
            logger::error!(
                error=?err,
                "Invalid merchant routing algorithm, falling back to default"
            );
        })
        .ok()
        .flatten()
        .unwrap_or_default();

    let session_routing_stage = routing::SessionRoutingStage {
        ctx: routing::SessionRoutingContext {
            routing_algorithm: routing_algorithm.into(),
        },
    };

    let outcome = session_routing_stage
        .route(session_input)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error performing session routing stage")?;

    payment_data.set_routing_approach_in_attempt(Some(outcome.routing_approach));

    let final_list = connectors.filter_and_validate_for_session_flow(&outcome.session_output)?;

    Ok(final_list)
}

pub struct SessionTokenRoutingResult {
    pub final_result: api::SessionConnectorDatas,
    pub routing_result:
        FxHashMap<common_enums::PaymentMethodType, Vec<api::routing::SessionRoutingChoice>>,
}

#[cfg(feature = "v2")]
pub async fn perform_session_token_routing<F, D>(
    state: SessionState,
    business_profile: &domain::Profile,
    platform: domain::Platform,
    payment_data: &D,
    connectors: api::SessionConnectorDatas,
) -> RouterResult<SessionTokenRoutingResult>
where
    F: Clone,
    D: OperationSessionGetters<F>,
{
    let chosen = connectors.apply_filter_for_session_routing();
    let sfr = routing::SessionFlowRoutingInput {
        country: payment_data
            .get_payment_intent()
            .billing_address
            .as_ref()
            .and_then(|address| address.get_inner().address.as_ref())
            .and_then(|details| details.country),
        payment_intent: payment_data.get_payment_intent(),

        chosen,
    };
    let result = routing::perform_session_flow_routing(
        &state,
        platform.get_processor().get_key_store(),
        sfr,
        business_profile,
        &enums::TransactionType::Payment,
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("error performing session flow routing")?;

    let final_list = connectors.filter_and_validate_for_session_flow(&result)?;
    Ok(SessionTokenRoutingResult {
        final_result: final_list,
        routing_result: result,
    })
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn route_connector_v2_for_payments(
    state: &SessionState,
    platform: &domain::Platform,
    business_profile: &domain::Profile,
    transaction_data: core_routing::PaymentsDslInput<'_>,
    routing_data: &mut storage::RoutingData,
    _mandate_type: Option<api::MandateTransactionType>,
) -> RouterResult<ConnectorCallType> {
    let routing_algorithm_id = routing_data
        .algorithm_requested
        .as_ref()
        .or(business_profile.routing_algorithm_id.as_ref());

    let dimensions = Dimensions::new()
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_profile_id(business_profile.get_id().clone());

    let (connectors, _) = routing::perform_static_routing_v1(
        state,
        platform.get_processor().get_account().get_id(),
        &dimensions,
        routing_algorithm_id,
        business_profile,
        &TransactionData::Payment(transaction_data.clone()),
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)?;

    let connectors = routing::perform_eligibility_analysis_with_fallback(
        &state.clone(),
        platform.get_processor().get_key_store(),
        connectors,
        &TransactionData::Payment(transaction_data),
        None,
        business_profile,
        None,
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("failed eligibility analysis and fallback")?;

    connectors
        .first()
        .map(|conn| {
            routing_data.routed_through = Some(conn.connector.to_string());
            routing_data.merchant_connector_id = conn.merchant_connector_id.clone();
            api::ConnectorData::get_connector_by_name(
                &state.conf.connectors,
                &conn.connector.to_string(),
                api::GetToken::Connector,
                conn.merchant_connector_id.clone(),
            )
        })
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)?
        .map(|connector_data| ConnectorCallType::PreDetermined(connector_data.into()))
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn static_dynamic_routing_v1_for_payments(
    state: &SessionState,
    key_store: &domain::MerchantKeyStore,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    business_profile: &domain::Profile,
    payment_dsl_input: core_routing::PaymentsDslInput<'_>,
    backend_input: euclid::backend::BackendInput,
    fallback_config: Vec<api_models::routing::RoutableConnectorChoice>,
    preferred_connector: Option<String>,
    active_mca_ids: Option<&HashSet<id_type::MerchantConnectorAccountId>>,
) -> RouterResult<routing::RoutingConnectorOutcomeWithApproachAndEligibility> {
    let (static_connectors, static_approach) = routing::perform_static_routing_locally(
        state,
        business_profile,
        &payment_dsl_input,
        &backend_input,
        &fallback_config,
    )
    .await?;

    let (connectors, routing_approach) = if let Some(active_mca_ids) = active_mca_ids {
        routing::perform_hybrid_routing_if_enabled(
            state,
            key_store,
            business_profile,
            dimensions,
            &payment_dsl_input,
            &backend_input,
            &fallback_config,
            &static_connectors,
            static_approach,
            preferred_connector,
            active_mca_ids,
        )
        .await
    } else {
        (static_connectors, static_approach)
    };

    Ok(routing::RoutingConnectorOutcomeWithApproachAndEligibility {
        connectors,
        routing_approach,
        requires_eligibility: true,
    })
}

#[cfg(feature = "payouts")]
#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn route_connector_v1_for_payouts(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    transaction_data: &payouts::PayoutData,
    routing_data: &mut storage::RoutingData,
    eligible_connectors: Option<Vec<enums::RoutableConnectors>>,
) -> RouterResult<ConnectorCallType> {
    todo!()
}

#[cfg(feature = "payouts")]
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn route_connector_v1_for_payouts(
    state: &SessionState,
    processor: &domain::Processor,
    dimensions: &DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    business_profile: &domain::Profile,
    transaction_data: &payouts::PayoutData,
    routing_data: &mut storage::RoutingData,
    eligible_connectors: Option<Vec<enums::RoutableConnectors>>,
) -> RouterResult<ConnectorCallType> {
    let routing_algorithm_id = {
        let routing_algorithm = business_profile.payout_routing_algorithm.clone();

        let algorithm_ref = routing_algorithm
            .map(|ra| ra.parse_value::<api::routing::RoutingAlgorithmRef>("RoutingAlgorithmRef"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Could not decode merchant routing algorithm ref")?
            .unwrap_or_default();
        algorithm_ref.algorithm_id
    };

    let (connectors, _) = routing::perform_static_routing_v1(
        state,
        processor.get_account().get_id(),
        dimensions,
        routing_algorithm_id.as_ref(),
        business_profile,
        &TransactionData::Payout(transaction_data),
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let connectors = routing::perform_eligibility_analysis_with_fallback(
        &state.clone(),
        processor.get_key_store(),
        connectors,
        &TransactionData::Payout(transaction_data),
        eligible_connectors,
        business_profile,
        None,
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("failed eligibility analysis and fallback")?;
    let first_connector_choice = connectors
        .first()
        .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)
        .attach_printable("Empty connector list returned")?
        .clone();

    let connector_data = connectors
        .into_iter()
        .map(|conn| {
            api::ConnectorData::get_connector_by_name(
                &state.conf.connectors,
                &conn.connector.to_string(),
                api::GetToken::Connector,
                conn.merchant_connector_id,
            )
            .map(|connector_data| connector_data.into())
        })
        .collect::<CustomResult<Vec<_>, _>>()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Invalid connector name received")?;

    routing_data.routed_through = Some(first_connector_choice.connector.to_string());

    routing_data.merchant_connector_id = first_connector_choice.merchant_connector_id;

    Ok(ConnectorCallType::Retryable(connector_data))
}

#[cfg(feature = "v1")]
pub async fn tokenize_external_vault_alias_proxy(
    state: &SessionState,
    external_vault_pmd: &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    payment_method: common_enums::PaymentMethod,
    business_profile: &domain::Profile,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<String> {
    let alias_json = serde_json::to_string(external_vault_pmd)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to serialize external_vault_pmd for temp-locker tokenization")?;
    let token = common_utils::generate_id(consts::ID_LENGTH, "token");
    let intent_fulfillment_time = business_profile
        .get_order_fulfillment_time()
        .unwrap_or(consts::DEFAULT_FULFILLMENT_TIME);
    vault::create_tokenize_with_configurable_expiry(
        state,
        alias_json,
        None,
        token.clone(),
        key_store.key.get_inner(),
        Some(intent_fulfillment_time),
    )
    .await
    .attach_printable("Failed to store external_vault alias in temp locker")?;
    let token_data = storage::PaymentTokenData::temporary_generic(token.clone());
    ParentPaymentMethodToken::create_key_for_token((&token, payment_method))
        .insert(intent_fulfillment_time, token_data, state)
        .await?;
    Ok(token)
}

/// Proxy analogue of `tokenize_in_router_when_confirm_false_or_external_authentication`: creates
/// the vault-alias temp-locker token up front when external 3DS was requested, before the
/// eligibility/pre-authentication hook runs.
#[cfg(feature = "v1")]
pub async fn tokenize_in_router_when_external_authentication_proxy<F, D>(
    state: &SessionState,
    payment_data: &mut D,
    business_profile: &domain::Profile,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<()>
where
    F: Send + Clone,
    D: OperationSessionGetters<F> + OperationSessionSetters<F>,
{
    let is_external_authentication_requested = payment_data
        .get_payment_intent()
        .request_external_three_ds_authentication
        .unwrap_or(false);
    let external_vault_pmd = is_external_authentication_requested
        .then(|| payment_data.get_external_vault_pmd().cloned())
        .flatten();

    if let Some(external_vault_pmd) = external_vault_pmd {
        let payment_method = payment_data
            .get_payment_attempt()
            .payment_method
            .unwrap_or(common_enums::PaymentMethod::Card);

        let alias_token = tokenize_external_vault_alias_proxy(
            state,
            &external_vault_pmd,
            payment_method,
            business_profile,
            key_store,
        )
        .await
        .attach_printable(
            "Failed to create external vault alias token ahead of 3DS eligibility check",
        )?;
        payment_data.set_token(alias_token);
    }
    Ok(())
}

#[cfg(feature = "v1")]
pub(crate) async fn read_external_vault_alias_from_temp_locker(
    state: &SessionState,
    token: &str,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData> {
    let alias_json = vault::get_tokenized_data(state, token, false, key_store.key.get_inner())
        .await
        .attach_printable("Failed to read external_vault alias from temp locker")?
        .value1;
    serde_json::from_str(&alias_json)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to parse external_vault alias from temp locker")
}

#[cfg(feature = "v1")]
pub(crate) async fn resolve_external_vault_alias_from_payment_token(
    state: &SessionState,
    platform: &domain::Platform,
    payment_token: String,
    payment_method: common_enums::PaymentMethod,
) -> RouterResult<hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData> {
    let key_store = platform.get_processor().get_key_store();
    let token_data =
        helpers::retrieve_payment_token_data(state, payment_token, Some(payment_method)).await?;

    match token_data {
        storage::PaymentTokenData::TemporaryGeneric(generic) => {
            read_external_vault_alias_from_temp_locker(state, &generic.token, key_store).await
        }
        // A permanent (saved) payment method token has no CVC to recover here — the CVC-bearing
        // 3DS flow always resolves through a `TemporaryGeneric` alias instead. Fail loudly rather
        // than silently building a cvc-less card.
        storage::PaymentTokenData::Permanent(_) | storage::PaymentTokenData::PermanentCard(_) => {
            Err(errors::ApiErrorResponse::InternalServerError).attach_printable(
                "external vault alias resolution from a saved payment method token is not supported \
                 (no CVC recoverable from the modular service)",
            )
        }
        other => Err(errors::ApiErrorResponse::InternalServerError).attach_printable(format!(
            "unexpected payment_token kind for external vault alias resolution: {other:?}"
        ))?,
    }
}

#[cfg(feature = "v2")]
pub async fn payment_external_authentication(
    _state: SessionState,
    _platform: domain::Platform,
    _req: api_models::payments::PaymentsExternalAuthenticationRequest,
) -> RouterResponse<api_models::payments::PaymentsExternalAuthenticationResponse> {
    todo!()
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn payment_external_authentication<F: Clone + Sync>(
    state: SessionState,
    platform: domain::Platform,
    req: api_models::payments::PaymentsExternalAuthenticationRequest,
) -> RouterResponse<api_models::payments::PaymentsExternalAuthenticationResponse> {
    let db = &*state.store;
    let key_manager_state = &(&(state)).into();
    let processor_merchant_id = platform.get_processor().get_processor_merchant_id();
    let storage_scheme = platform.get_processor().get_storage_scheme();
    let payment_id = req.payment_id;
    let payment_intent = db
        .find_payment_intent_by_payment_id_processor_merchant_id(
            &payment_id,
            &processor_merchant_id,
            platform.get_processor().get_key_store(),
            storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;
    helpers::authenticate_client_secret(
        req.client_secret.as_ref().map(|cs| cs.peek()),
        &payment_intent,
    )?;
    let attempt_id = payment_intent.active_attempt.get_id().clone();
    let payment_attempt = db
        .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
            &payment_intent.payment_id,
            &processor_merchant_id,
            &attempt_id.clone(),
            storage_scheme,
            platform.get_processor().get_key_store(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;
    if payment_attempt.external_three_ds_authentication_attempted != Some(true) {
        Err(errors::ApiErrorResponse::PreconditionFailed {
            message:
                "You cannot authenticate this payment because payment_attempt.external_three_ds_authentication_attempted is false".to_owned(),
        })?
    }
    helpers::validate_payment_status_against_allowed_statuses(
        payment_intent.status,
        &[storage_enums::IntentStatus::RequiresCustomerAction],
        "authenticate",
    )?;

    let optional_customer = match &payment_intent.customer_id {
        Some(customer_id) => {
            let use_merchant_reference_id =
                helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
                    &state,
                    platform.get_provider(),
                    Some(customer_id),
                )
                .await;
            Some(
                state
                    .store
                    .find_customer_by_customer_id_merchant_id(
                        customer_id,
                        platform.get_provider().get_account().get_id(),
                        platform.get_provider().get_key_store(),
                        platform.get_provider().get_account().storage_scheme,
                        use_merchant_reference_id,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable_lazy(|| {
                        format!("error while finding customer with customer_id {customer_id:?}")
                    })?,
            )
        }
        None => None,
    };

    let profile_id = payment_intent
        .profile_id
        .as_ref()
        .get_required_value("profile_id")
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("'profile_id' not set in payment intent")?;
    let currency = payment_attempt.currency.get_required_value("currency")?;
    let amount = payment_attempt.get_total_amount();
    let shipping_address = helpers::create_or_find_address_for_payment_by_request(
        &state,
        None,
        payment_intent.shipping_address_id.as_deref(),
        &processor_merchant_id,
        payment_intent.customer_id.as_ref(),
        platform.get_processor().get_key_store(),
        &payment_intent.payment_id,
        storage_scheme.inner(),
    )
    .await?;
    let billing_address = helpers::create_or_find_address_for_payment_by_request(
        &state,
        None,
        payment_attempt
            .payment_method_billing_address_id
            .as_deref()
            .or(payment_intent.billing_address_id.as_deref()),
        &processor_merchant_id,
        payment_intent.customer_id.as_ref(),
        platform.get_processor().get_key_store(),
        &payment_intent.payment_id,
        storage_scheme.inner(),
    )
    .await?;
    let authentication_connector = payment_attempt
        .authentication_connector
        .clone()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("authentication_connector not found in payment_attempt")?;
    let merchant_connector_account = helpers::get_merchant_connector_account(
        &state,
        platform.get_processor(),
        None,
        profile_id,
        authentication_connector.as_str(),
        None,
    )
    .await?;

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(platform.get_processor().get_key_store(), profile_id)
        .await
        .change_context(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    let browser_info: Option<BrowserInformation> = payment_attempt
        .browser_info
        .clone()
        .map(|browser_information| browser_information.parse_value("BrowserInformation"))
        .transpose()
        .change_context(errors::ApiErrorResponse::InvalidDataValue {
            field_name: "browser_info".into(),
        })?;
    let payment_connector_name = payment_attempt
        .connector
        .as_ref()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("missing connector in payment_attempt")?;
    let return_url = Some(
        PaymentCallbackRoute::authorize_url(
            &state.base_url,
            state.payment_callback_config().await?.mode,
            &ConnectorCallbackPath {
                payment_id: payment_attempt.payment_id.clone(),
                merchant_id: payment_attempt.processor_merchant_id.clone(),
                connector: payment_connector_name.to_string(),
            },
        )
        .persist(&state)
        .await?,
    );
    let webhook_url = merchant_connector_account
        .get_webhook_url(&state.base_url)
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable(
            "Failed to construct the connector webhook URL: merchant connector account is a cached value without a merchant_connector_id",
        )?;

    let authentication_details = business_profile
        .authentication_connector_details
        .clone()
        .get_required_value("authentication_connector_details")
        .attach_printable("authentication_connector_details not configured by the merchant")?;

    let provider_business_profile = helpers::resolve_provider_profile(&state, &platform, &business_profile)
        .await
        .inspect_err(|err| {
            logger::error!(resolve_provider_profile_error=?err, "Failed to resolve provider profile for external-vault probe");
        })?;

    let is_external_vault_payment = if provider_business_profile
        .external_vault_details
        .is_external_vault_enabled()
    {
        match payment_attempt.payment_token.as_ref() {
            Some(token) => read_external_vault_alias_from_temp_locker(
                &state,
                token,
                platform.get_processor().get_key_store(),
            )
            .await
            .is_ok(),
            None => false,
        }
    } else {
        false
    };
    let authentication_response = if is_external_vault_payment {
        Box::pin(authentication_core::perform_authentication_proxy(
            &state,
            &platform,
            &payment_intent,
            &payment_attempt,
            &business_profile,
            amount,
            currency,
            billing_address.as_ref().map(|address| address.into()),
            shipping_address.as_ref().map(|address| address.into()),
            optional_customer.and_then(|customer| customer.email.map(pii::Email::from)),
            HeaderPayload::default(),
            req.device_channel,
            req.sdk_information,
            req.threeds_method_comp_ind,
        ))
        .await?
    } else if helpers::is_merchant_eligible_authentication_service(platform.get_processor(), &state)
        .await?
    {
        let authentication_id = payment_attempt
            .authentication_id
            .clone()
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("missing authentication_id in payment_attempt")?;

        let authenticate_req = api_models::authentication::AuthenticationAuthenticateRequest {
            authentication_id: authentication_id.clone(),
            client_secret: None,
            sdk_information: req.sdk_information.clone(),
            device_channel: req.device_channel,
            threeds_method_comp_ind: req.threeds_method_comp_ind,
        };
        // If micro service is enabled we do api call else do internal function call
        let response = if let Some(auth_config) = &state.conf.micro_services.authentication_service
        {
            let req_identifier = router_env::RequestIdentifier::new("x-request-id");
            let client = crate::core::authentication_client::AuthenticationServiceClient::new(
                auth_config,
                &req_identifier,
            )
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to create auth client")?;

            crate::core::authentication_client::AuthenticationAuthenticateFlow::call(
                &state,
                &client,
                authenticate_req,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to call authentication authenticate flow")?
        } else {
            Box::pin(
                crate::core::unified_authentication_service::authentication_authenticate_core(
                    state.clone(),
                    platform.clone(),
                    authenticate_req,
                    services::api::AuthFlow::Client,
                ),
            )
            .await?
            .get_json_body()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get json body from authentication authenticate response")?
        };

        let attempt_update = storage::PaymentAttemptUpdate::AuthenticationUpdate {
            status: payment_attempt.status,
            external_three_ds_authentication_attempted: Some(true),
            external_threeds_authentication_type: response.transaction_status.as_ref().and_then(
                |transaction_status| match transaction_status {
                    common_enums::TransactionStatus::ChallengeRequired
                    | common_enums::TransactionStatus::ChallengeRequiredDecoupledAuthentication
                    | common_enums::TransactionStatus::SecurePaymentConfirmationRequired => {
                        Some(common_enums::DecoupledAuthenticationType::Challenge)
                    }
                    common_enums::TransactionStatus::Success => {
                        Some(common_enums::DecoupledAuthenticationType::Frictionless)
                    }
                    _ => None,
                },
            ),
            authentication_connector: response.authentication_connector.map(|c| c.to_string()),
            authentication_id: Some(response.authentication_id.clone()),
            updated_by: storage_scheme.inner().to_string(),
        };

        db.update_payment_attempt_with_attempt_id(
            payment_attempt.clone(),
            attempt_update,
            storage_scheme,
            platform.get_processor().get_key_store(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while updating the payment_attempt")?;

        authentication::AuthenticationResponse {
            trans_status: response
                .transaction_status
                .unwrap_or(common_enums::TransactionStatus::VerificationNotPerformed),
            acs_url: response.acs_url,
            challenge_request: response.challenge_request,
            acs_reference_number: response.acs_reference_number,
            acs_trans_id: response.acs_trans_id,
            three_dsserver_trans_id: response.three_ds_server_transaction_id,
            acs_signed_content: response.acs_signed_content,
            challenge_request_key: None,
            error_message: response.error_message,
        }
    } else {
        let authentication = db
            .find_authentication_by_processor_merchant_id_authentication_id(
                &processor_merchant_id,
                &payment_attempt
                    .authentication_id
                    .clone()
                    .ok_or(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("missing authentication_id in payment_attempt")?,
                platform.get_processor().get_key_store(),
                key_manager_state,
                storage_scheme.inner(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error while fetching authentication record")?;
        let payment_method_details =
            Box::pin(helpers::get_payment_method_details_from_payment_token(
                &state,
                &payment_attempt,
                &payment_intent,
                &platform,
                storage_scheme.inner(),
            ))
            .await?
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("missing payment_method_details")?;
        Box::pin(authentication_core::perform_authentication(
            &state,
            business_profile.merchant_id,
            authentication_connector,
            payment_method_details.0,
            payment_method_details.1,
            billing_address
                .as_ref()
                .map(|address| address.into())
                .ok_or(errors::ApiErrorResponse::MissingRequiredField {
                    field_name: "billing_address".into(),
                })?,
            shipping_address.as_ref().map(|address| address.into()),
            browser_info,
            merchant_connector_account,
            Some(amount),
            Some(currency),
            authentication::MessageCategory::Payment,
            req.device_channel,
            authentication,
            return_url,
            req.sdk_information,
            req.threeds_method_comp_ind,
            optional_customer.and_then(|customer| customer.email.map(pii::Email::from)),
            webhook_url,
            authentication_details.three_ds_requestor_url.clone(),
            payment_intent.psd2_sca_exemption_type,
            payment_intent.payment_id,
            payment_intent.force_3ds_challenge_trigger.unwrap_or(false),
            platform.get_processor().get_key_store(),
            storage_scheme.inner(),
        ))
        .await?
    };
    Ok(services::ApplicationResponse::Json(
        api_models::payments::PaymentsExternalAuthenticationResponse {
            transaction_status: authentication_response.trans_status,
            acs_url: authentication_response
                .acs_url
                .as_ref()
                .map(ToString::to_string),
            challenge_request: authentication_response.challenge_request,
            // If challenge_request_key is None, we send "creq" as a static value which is standard 3DS challenge form field name
            challenge_request_key: authentication_response
                .challenge_request_key
                .or(Some(consts::CREQ_CHALLENGE_REQUEST_KEY.to_string())),
            acs_reference_number: authentication_response.acs_reference_number,
            acs_trans_id: authentication_response.acs_trans_id,
            three_dsserver_trans_id: authentication_response.three_dsserver_trans_id,
            acs_signed_content: authentication_response.acs_signed_content,
            three_ds_requestor_url: authentication_details.three_ds_requestor_url,
            three_ds_requestor_app_url: authentication_details.three_ds_requestor_app_url,
            error_message: authentication_response.error_message,
        },
    ))
}

#[instrument(skip_all)]
#[cfg(feature = "v2")]
pub async fn payment_start_redirection(
    state: SessionState,
    platform: domain::Platform,
    req: api_models::payments::PaymentStartRedirectionRequest,
) -> RouterResponse<serde_json::Value> {
    let db = &*state.store;

    let storage_scheme = platform.get_processor().get_storage_scheme();

    let payment_intent = db
        .find_payment_intent_by_id(
            &req.id,
            platform.get_processor().get_key_store(),
            storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

    //TODO: send valid html error pages in this case, or atleast redirect to valid html error pages
    utils::when(
        payment_intent.status != storage_enums::IntentStatus::RequiresCustomerAction,
        || {
            Err(errors::ApiErrorResponse::PaymentUnexpectedState {
                current_flow: "PaymentStartRedirection".to_string(),
                field_name: "status".into(),
                current_value: payment_intent.status.to_string(),
                states: ["requires_customer_action".to_string()].join(", "),
            })
        },
    )?;

    let payment_attempt = db
        .find_payment_attempt_by_id(
            platform.get_processor().get_key_store(),
            payment_intent
                .active_attempt_id
                .as_ref()
                .ok_or(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("missing active attempt in payment_intent")?,
            storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error while fetching payment_attempt")?;
    let redirection_data = payment_attempt
        .redirection_data
        .clone()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("missing authentication_data in payment_attempt")?;

    let mut sdk_callback_urls = callback_urls::SdkCallbackUrls::default();
    let connector_name = payment_attempt
        .connector
        .as_deref()
        .get_required_value("connector")?;
    let connector = api::ConnectorData::convert_connector(connector_name)?;
    let callback_url = sdk_callback_urls
        .redirection_form_callback_url(
            connector.get_redirect_callback(&redirection_data),
            &state.base_url,
            state.payment_callback_config().await?.mode,
            &ConnectorCallbackPath {
                payment_id: payment_attempt.payment_id.clone(),
                merchant_id: payment_attempt.processor_merchant_id.clone(),
                connector: connector.id().to_string(),
            },
            None,
        )
        .cloned();
    sdk_callback_urls.persist(&state).await?;

    Ok(services::ApplicationResponse::Form(Box::new(
        services::RedirectionFormData {
            callback_url,
            redirect_form: redirection_data,
            payment_method_data: None,
            amount: payment_attempt.amount_details.get_net_amount().to_string(),
            currency: payment_intent.amount_details.currency.to_string(),
        },
    )))
}

#[instrument(skip_all)]
pub async fn get_extended_card_info(
    state: SessionState,
    merchant_id: id_type::MerchantId,
    payment_id: id_type::PaymentId,
) -> RouterResponse<payments_api::ExtendedCardInfoResponse> {
    let redis_conn = state
        .store
        .get_redis_conn()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?;

    let key = helpers::get_redis_key_for_extended_card_info(&merchant_id, &payment_id);
    let payload = redis_conn
        .get_key::<String>(&key.into())
        .await
        .change_context(errors::ApiErrorResponse::ExtendedCardInfoNotFound)?;

    Ok(services::ApplicationResponse::Json(
        payments_api::ExtendedCardInfoResponse { payload },
    ))
}

#[cfg(all(feature = "olap", feature = "v1"))]
pub async fn payments_manual_update(
    state: SessionState,
    req: api_models::payments::PaymentsManualUpdateRequest,
) -> RouterResponse<api_models::payments::PaymentsManualUpdateResponse> {
    let api_models::payments::PaymentsManualUpdateRequest {
        payment_id,
        attempt_id,
        merchant_id,
        attempt_status,
        error_code,
        error_message,
        error_reason,
        connector_transaction_id,
        amount_capturable,
        update_amount_captured,
        amount_captured,
    } = req;
    let key_store_master_key = state.store.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the key store by merchant_id")?;
    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the merchant_account by merchant_id")?;

    let processor_account =
        domain::ProcessorMerchantAccount::from_untagged(merchant_account.clone());
    let processor_key_store = domain::ProcessorKeyStore::from_untagged(key_store);
    let processor_merchant_id = processor_account.get_processor_merchant_id();
    let processor_storage_scheme = processor_account.get_storage_scheme();
    let payment_attempt = state
        .store
        .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
            &payment_id,
            &processor_merchant_id,
            &attempt_id.clone(),
            processor_storage_scheme,
            &processor_key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable(
            "Error while fetching the payment_attempt by payment_id, merchant_id and attempt_id",
        )?;

    if let Some(amount_capturable) = amount_capturable {
        utils::when(
            amount_capturable > payment_attempt.net_amount.get_total_amount(),
            || {
                Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "amount_capturable should be less than or equal to amount".to_string(),
                })
            },
        )?;
    }

    if let Some(amount_captured) = amount_captured {
        utils::when(update_amount_captured == Some(true), || {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "amount_captured cannot be provided when update_amount_captured is true"
                    .to_string(),
            })
        })?;
        utils::when(
            amount_captured > payment_attempt.net_amount.get_total_amount(),
            || {
                Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "amount_captured should be less than or equal to amount".to_string(),
                })
            },
        )?;
    }

    let payment_intent = state
        .store
        .find_payment_intent_by_payment_id_processor_merchant_id(
            &payment_id,
            &processor_merchant_id,
            &processor_key_store,
            processor_storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while fetching the payment_intent by payment_id, merchant_id")?;

    let calculated_amount_captured = if update_amount_captured == Some(true) {
        if amount_capturable.is_some() {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "amount_capturable cannot be provided when update_amount_captured is true"
                    .to_string(),
            }
            .into());
        }

        if let Some(status) = attempt_status {
            utils::when(
                !matches!(
                    status,
                    enums::AttemptStatus::Charged
                        | enums::AttemptStatus::PartialCharged
                        | enums::AttemptStatus::PartialChargedAndChargeable
                        | enums::AttemptStatus::Voided
                        | enums::AttemptStatus::VoidedPostCharge
                ),
                || {
                    Err(errors::ApiErrorResponse::InvalidRequestData {
                        message: "update_amount_captured can only be used for terminal statuses with captured funds: Charged, PartialCharged, PartialChargedAndChargeable, Voided, VoidedPostCharge".to_string(),
                    })
                },
            )?;
        }
        if let Some(existing_captured) = payment_intent.amount_captured {
            if existing_captured > MinorUnit::zero() {
                return Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "Cannot update amount_captured: payment intent already has amount_captured > 0".to_string(),
                }.into());
            }
        }
        let new_captured_amount = payment_attempt
            .amount_to_capture
            .unwrap_or(payment_attempt.net_amount.get_total_amount());
        Some(new_captured_amount)
    } else {
        amount_captured
    };

    let option_gsm = if let Some(((code, message), connector_name)) = error_code
        .as_ref()
        .zip(error_message.as_ref())
        .zip(payment_attempt.connector.as_ref())
    {
        let card_network = payment_attempt.extract_card_network();
        helpers::get_gsm_record(
            &state,
            connector_name.to_string(),
            // We need to get the unified_code and unified_message of the Authorize flow
            consts::PAYMENT_FLOW_STR,
            consts::AUTHORIZE_FLOW_STR,
            Some(code.to_string()),
            Some(message.to_string()),
            None, // issuer_error_code not available in manual update
            card_network,
        )
        .await
    } else {
        None
    };
    // Update the payment_attempt
    let attempt_update = storage::PaymentAttemptUpdate::ManualUpdate {
        status: attempt_status,
        error_code,
        error_message,
        error_reason,
        updated_by: merchant_account.storage_scheme.to_string(),
        unified_code: option_gsm.as_ref().and_then(|gsm| gsm.unified_code.clone()),
        unified_message: option_gsm.and_then(|gsm| gsm.unified_message),
        connector_transaction_id,
        amount_capturable,
    };
    let updated_payment_attempt = state
        .store
        .update_payment_attempt_with_attempt_id(
            payment_attempt.clone(),
            attempt_update,
            processor_storage_scheme,
            &processor_key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while updating the payment_attempt")?;
    // If the payment_attempt is active attempt for an intent, update the intent status
    let updated_amount_captured =
        if payment_intent.active_attempt.get_id() == payment_attempt.attempt_id {
            let intent_status = enums::IntentStatus::foreign_from(updated_payment_attempt.status);
            let payment_intent_update = storage::PaymentIntentUpdate::ManualUpdate {
                status: Some(intent_status),
                updated_by: merchant_account.storage_scheme.to_string(),
                amount_captured: calculated_amount_captured,
            };
            state
                .store
                .update_payment_intent(
                    payment_intent,
                    payment_intent_update,
                    &processor_key_store,
                    processor_storage_scheme,
                )
                .await
                .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
                .attach_printable("Error while updating payment_intent")?
                .amount_captured
        } else {
            None
        };
    Ok(services::ApplicationResponse::Json(
        api_models::payments::PaymentsManualUpdateResponse {
            payment_id: updated_payment_attempt.payment_id,
            attempt_id: updated_payment_attempt.attempt_id,
            merchant_id: updated_payment_attempt.merchant_id,
            attempt_status: updated_payment_attempt.status,
            error_code: updated_payment_attempt.error_code,
            error_message: updated_payment_attempt.error_message,
            error_reason: updated_payment_attempt.error_reason,
            connector_transaction_id: updated_payment_attempt.connector_transaction_id,
            amount_capturable: Some(updated_payment_attempt.amount_capturable),
            amount_captured: updated_amount_captured,
        },
    ))
}

// The next incrementable status is determined based on the merchant's intended
// capture amount. For example, if the authorized amount is 100 and the merchant
// attempts to capture 50, but the connector captures 110, the status will still
// be `partially_captured` since only the merchant's intended capture amount is
// considered when determining the next incrementable status.
//
// The merchant can update the status only to the next incrementable status or
// `failed`. Any attempt to update it to another status will be rejected.
#[cfg(all(feature = "olap", feature = "v1"))]
fn get_eligible_manual_update_statuses(
    payment_intent: &storage::PaymentIntent,
    payment_attempt: &storage::PaymentAttempt,
) -> HashSet<enums::ManualUpdateIntentStatus> {
    let total_amount = payment_attempt.net_amount.get_total_amount();
    let amount_to_capture = payment_attempt.amount_to_capture.unwrap_or(total_amount);
    let amount_capturable = payment_attempt.amount_capturable;
    let amount_received = payment_intent.amount_captured;

    // `Failed` is always a valid target alongside whichever single status the payment's
    // capture method and amounts point to below, so it's factored out here instead of
    // repeating it in every match arm.
    let mut eligible_statuses = HashSet::from([enums::ManualUpdateIntentStatus::Failed]);

    let non_failed_status = match payment_attempt.capture_method.unwrap_or_default() {
        // Scheduled behaves like Automatic capture for this purpose.
        enums::CaptureMethod::Automatic | enums::CaptureMethod::Scheduled => {
            enums::ManualUpdateIntentStatus::Succeeded
        }
        enums::CaptureMethod::Manual | enums::CaptureMethod::SequentialAutomatic => {
            match amount_received {
                None if payment_intent
                    .enable_partial_authorization
                    .map(|enable_partial_authorization| enable_partial_authorization.is_true())
                    .unwrap_or(false)
                    && amount_capturable < total_amount =>
                {
                    enums::ManualUpdateIntentStatus::PartiallyAuthorizedAndRequiresCapture
                }
                None => enums::ManualUpdateIntentStatus::RequiresCapture,
                Some(_) if amount_to_capture < total_amount => {
                    enums::ManualUpdateIntentStatus::PartiallyCaptured
                }
                Some(_) => enums::ManualUpdateIntentStatus::Succeeded,
            }
        }
        enums::CaptureMethod::ManualMultiple => match amount_received {
            None if payment_intent
                .enable_partial_authorization
                .map(|enable_partial_authorization| enable_partial_authorization.is_true())
                .unwrap_or(false)
                && amount_capturable < total_amount =>
            {
                enums::ManualUpdateIntentStatus::PartiallyAuthorizedAndRequiresCapture
            }
            None => enums::ManualUpdateIntentStatus::RequiresCapture,
            Some(_) if amount_capturable != MinorUnit::zero() => {
                enums::ManualUpdateIntentStatus::PartiallyCapturedAndCapturable
            }

            Some(_) => enums::ManualUpdateIntentStatus::Succeeded,
        },
    };

    eligible_statuses.insert(non_failed_status);
    eligible_statuses
}

#[cfg(all(feature = "olap", feature = "v1"))]
pub async fn payments_manual_status_update_eligible_statuses(
    state: SessionState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<id_type::ProfileId>,
    payment_id: id_type::PaymentId,
) -> RouterResponse<api_models::payments::PaymentsManualStatusUpdateEligibleStatusesResponse> {
    let merchant_id = platform.get_processor().get_processor_merchant_id();

    let key_store_master_key = state.store.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the key store by merchant_id")?;

    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the merchant_account by merchant_id")?;

    let processor_account = domain::ProcessorMerchantAccount::from_untagged(merchant_account);
    let processor_key_store = domain::ProcessorKeyStore::from_untagged(key_store);
    let processor_merchant_id = processor_account.get_processor_merchant_id();
    let processor_storage_scheme = processor_account.get_storage_scheme();

    let payment_intent = state
        .store
        .find_payment_intent_by_payment_id_processor_merchant_id(
            &payment_id,
            &processor_merchant_id,
            &processor_key_store,
            processor_storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while fetching the payment_intent by payment_id, merchant_id")?;

    core_utils::validate_profile_id_from_auth_layer(profile_id_from_auth_layer, &payment_intent)?;

    if payment_intent.status != enums::IntentStatus::Conflicted {
        return Err(errors::ApiErrorResponse::InvalidRequestData {
            message: format!(
                "Payment status must be 'conflicted' to check eligible manual update statuses, current status is '{}'",
                payment_intent.status
            ),
        }
        .into());
    }

    let attempt_id = payment_intent.active_attempt.get_id();

    let payment_attempt = state
        .store
        .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
            &payment_id,
            &processor_merchant_id,
            &attempt_id,
            processor_storage_scheme,
            &processor_key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while fetching the payment_attempt")?;

    let eligible_statuses = get_eligible_manual_update_statuses(&payment_intent, &payment_attempt);

    Ok(services::ApplicationResponse::Json(
        api_models::payments::PaymentsManualStatusUpdateEligibleStatusesResponse {
            payment_id,
            eligible_statuses,
        },
    ))
}

#[cfg(all(feature = "olap", feature = "v1"))]
pub async fn payments_manual_status_update(
    state: SessionState,
    platform: domain::Platform,
    profile_id_from_auth_layer: Option<id_type::ProfileId>,
    payment_id: id_type::PaymentId,
    req: api_models::payments::PaymentsManualStatusUpdateRequest,
) -> RouterResponse<api_models::payments::PaymentsManualStatusUpdateResponse> {
    let api_models::payments::PaymentsManualStatusUpdateRequest { intent_status } = req;

    let merchant_id = platform.get_processor().get_processor_merchant_id();

    let key_store_master_key = state.store.get_master_key().to_vec().into();
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(&merchant_id, &key_store_master_key)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the key store by merchant_id")?;

    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
        .attach_printable("Error while fetching the merchant_account by merchant_id")?;

    let processor_account =
        domain::ProcessorMerchantAccount::from_untagged(merchant_account.clone());
    let processor_key_store = domain::ProcessorKeyStore::from_untagged(key_store);
    let processor_merchant_id = processor_account.get_processor_merchant_id();
    let processor_storage_scheme = processor_account.get_storage_scheme();

    let payment_intent = state
        .store
        .find_payment_intent_by_payment_id_processor_merchant_id(
            &payment_id,
            &processor_merchant_id,
            &processor_key_store,
            processor_storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while fetching the payment_intent by payment_id, merchant_id")?;

    core_utils::validate_profile_id_from_auth_layer(profile_id_from_auth_layer, &payment_intent)?;

    if !matches!(
        payment_intent.status,
        enums::IntentStatus::Review | enums::IntentStatus::Conflicted
    ) {
        return Err(errors::ApiErrorResponse::InvalidRequestData {
            message: format!(
                "Payment status must be 'review' or 'conflicted' to perform manual status update, current status is '{}'",
                payment_intent.status
            ),
        }
        .into());
    }

    let attempt_id = payment_intent.active_attempt.get_id();

    let payment_attempt = state
        .store
        .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
            &payment_id,
            &processor_merchant_id,
            &attempt_id,
            processor_storage_scheme,
            &processor_key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while fetching the payment_attempt")?;

    if payment_intent.status == enums::IntentStatus::Review {
        if !matches!(
            intent_status,
            enums::ManualUpdateIntentStatus::Succeeded | enums::ManualUpdateIntentStatus::Failed
        ) {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Only 'succeeded' or 'failed' are valid manual status update targets from the 'review' state".to_string(),
            }
            .into());
        }

        if payment_attempt.status != enums::AttemptStatus::CaptureReview {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: format!(
                    "Payment attempt status must be 'capture_review' to perform manual status update, current status is '{}'",
                    payment_attempt.status
                ),
            }
            .into());
        }
    } else {
        let eligible_statuses =
            get_eligible_manual_update_statuses(&payment_intent, &payment_attempt);
        if !eligible_statuses.contains(&intent_status) {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: format!(
                    "'{intent_status:?}' is not a valid manual status update target for this payment's current state. Eligible statuses are '{eligible_statuses:?}'"
                ),
            }
            .into());
        }
    }

    let attempt_update = storage::PaymentAttemptUpdate::StatusUpdate {
        status: intent_status.to_attempt_status(),
        updated_by: merchant_account.storage_scheme.to_string(),
    };

    let updated_payment_attempt = state
        .store
        .update_payment_attempt_with_attempt_id(
            payment_attempt,
            attempt_update,
            processor_storage_scheme,
            &processor_key_store,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while updating the payment_attempt")?;

    let intent_status = intent_status.to_intent_status();

    let intent_update = storage::PaymentIntentUpdate::ManualUpdate {
        status: Some(intent_status),
        updated_by: merchant_account.storage_scheme.to_string(),
        amount_captured: None,
    };

    state
        .store
        .update_payment_intent(
            payment_intent,
            intent_update,
            &processor_key_store,
            processor_storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable("Error while updating payment_intent")?;

    Ok(services::ApplicationResponse::Json(
        api_models::payments::PaymentsManualStatusUpdateResponse {
            payment_id,
            attempt_id: updated_payment_attempt.attempt_id,
            intent_status,
            attempt_status: updated_payment_attempt.status,
        },
    ))
}

// Trait for Eligibility Checks
#[cfg(feature = "v1")]
#[async_trait::async_trait]
trait EligibilityCheck {
    type Output;

    // Determine if the check should be run based on the runtime checks
    async fn should_run(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        profile_id: &id_type::ProfileId,
    ) -> CustomResult<bool, errors::ApiErrorResponse>;

    // Run the actual check and return the SDK Next Action if applicable
    async fn execute_check(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        payment_elgibility_data: &PaymentEligibilityData,
        business_profile: &domain::Profile,
    ) -> CustomResult<Self::Output, errors::ApiErrorResponse>;

    fn transform(output: Self::Output) -> Option<api_models::payments::SdkNextAction>;
}

// Result of an Eligibility Check
#[cfg(feature = "v1")]
#[derive(Debug, Clone)]
pub enum CheckResult {
    Allow,
    Deny {
        message: String,
        code: Option<common_enums::BlockReasonCode>,
    },
}

#[cfg(feature = "v1")]
impl From<CheckResult> for Option<api_models::payments::SdkNextAction> {
    fn from(result: CheckResult) -> Self {
        match result {
            CheckResult::Allow => None,
            CheckResult::Deny { message, code } => Some(api_models::payments::SdkNextAction {
                next_action: api_models::payments::NextActionCall::Deny { message, code },
                should_block_confirm: None,
            }),
        }
    }
}

// Perform Blocklist Check for the Card Number provided in Payment Method Data
#[cfg(feature = "v1")]
struct BlockListCheck;

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl EligibilityCheck for BlockListCheck {
    type Output = CheckResult;

    async fn should_run(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        profile_id: &id_type::ProfileId,
    ) -> CustomResult<bool, errors::ApiErrorResponse> {
        let dimensions = Dimensions::new()
            .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
            .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
            .with_profile_id(profile_id.clone());

        Ok(dimensions
            .get_payment_blocklist_guard(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                None,
            )
            .await)
    }

    async fn execute_check(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        payment_elgibility_data: &PaymentEligibilityData,
        business_profile: &domain::Profile,
    ) -> CustomResult<CheckResult, errors::ApiErrorResponse> {
        // Decrypt first so the blocklist runs against the DPAN. On skip (no MCA, keys not
        // configured) we fall back to the encrypted data, which yields no probes.
        let decrypted_payment_method_data = match (
            &payment_elgibility_data.payment_method_data,
            payment_elgibility_data.merchant_connector_id.as_ref(),
        ) {
            (
                Some(domain::EligibilityPaymentMethodData::Wallet(domain::WalletData::GooglePay(
                    google_pay_data,
                ))),
                Some(merchant_connector_id),
            ) if google_pay_data
                .tokenization_data
                .get_decrypted_google_pay_payment_data_optional()
                .is_none() =>
            {
                decrypt_google_pay_wallet_for_eligibility(
                    state,
                    platform.get_processor(),
                    merchant_connector_id,
                    google_pay_data,
                )
                .await?
            }
            (
                Some(domain::EligibilityPaymentMethodData::Wallet(domain::WalletData::ApplePay(
                    apple_pay_data,
                ))),
                Some(merchant_connector_id),
            ) if apple_pay_data
                .payment_data
                .get_decrypted_apple_pay_payment_data_optional()
                .is_none() =>
            {
                decrypt_apple_pay_wallet_for_eligibility(
                    state,
                    platform.get_processor(),
                    business_profile,
                    merchant_connector_id,
                    apple_pay_data,
                )
                .await?
            }
            _ => None,
        };
        let payment_method_data = decrypted_payment_method_data
            .or_else(|| payment_elgibility_data.payment_method_data.clone());

        let block_reason = blocklist_utils::check_blocklist(
            state,
            platform.get_processor(),
            common_enums::BlocklistTransactionType::Payment,
            &payment_method_data,
            business_profile,
        )
        .await?;
        match block_reason {
            Some(reason) => {
                logger::warn!(block_reason = ?reason, "Payment blocked by blocklist");
                Ok(CheckResult::Deny {
                    message: reason.error_message(),
                    code: Some(reason.into()),
                })
            }
            None => Ok(CheckResult::Allow),
        }
    }

    fn transform(output: CheckResult) -> Option<api_models::payments::SdkNextAction> {
        output.into()
    }
}

// Perform Card Testing Guard Check
#[cfg(feature = "v1")]
struct CardTestingCheck;

#[cfg(feature = "v1")]
#[async_trait::async_trait]
impl EligibilityCheck for CardTestingCheck {
    type Output = CheckResult;

    async fn should_run(
        &self,
        _state: &SessionState,
        _platform: &domain::Platform,
        _profile_id: &id_type::ProfileId,
    ) -> CustomResult<bool, errors::ApiErrorResponse> {
        // This check is always run as there is no runtime config enablement
        Ok(true)
    }

    async fn execute_check(
        &self,
        state: &SessionState,
        platform: &domain::Platform,
        payment_elgibility_data: &PaymentEligibilityData,
        business_profile: &domain::Profile,
    ) -> CustomResult<CheckResult, errors::ApiErrorResponse> {
        let dimensions = Dimensions::new()
            .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
            .with_organization_id(platform.get_processor().get_account().get_org_id().clone())
            .with_profile_id(business_profile.get_id().clone());

        match &payment_elgibility_data.payment_method_data {
            Some(domain::EligibilityPaymentMethodData::Card(card)) => {
                match card_testing_guard_utils::validate_card_testing_guard_checks(
                    state,
                    payment_elgibility_data
                        .browser_info
                        .as_ref()
                        .map(|browser_info| browser_info.peek()),
                    card.card_number.clone(),
                    &payment_elgibility_data.payment_intent.customer_id,
                    business_profile,
                    &dimensions,
                )
                .await
                {
                    // If validation succeeds, allow the payment
                    Ok(_) => Ok(CheckResult::Allow),
                    // If validation fails, check the error type
                    Err(e) => match e.current_context() {
                        // If it's a PreconditionFailed error, deny with message
                        errors::ApiErrorResponse::PreconditionFailed { message } => {
                            Ok(CheckResult::Deny {
                                message: message.to_string(),
                                code: None,
                            })
                        }
                        // For any other error, propagate it
                        _ => Err(e),
                    },
                }
            }
            // If payment method is not card, allow
            _ => Ok(CheckResult::Allow),
        }
    }

    fn transform(output: CheckResult) -> Option<api_models::payments::SdkNextAction> {
        output.into()
    }
}

// Eligibility Pipeline to run all the eligibility checks in sequence
#[cfg(feature = "v1")]
pub struct EligibilityHandler {
    state: SessionState,
    platform: domain::Platform,
    payment_eligibility_data: PaymentEligibilityData,
    business_profile: domain::Profile,
}

#[cfg(feature = "v1")]
impl EligibilityHandler {
    fn new(
        state: SessionState,
        platform: domain::Platform,
        payment_eligibility_data: PaymentEligibilityData,
        business_profile: domain::Profile,
    ) -> Self {
        Self {
            state,
            platform,
            payment_eligibility_data,
            business_profile,
        }
    }

    async fn run_check<C: EligibilityCheck>(
        &self,
        check: C,
    ) -> CustomResult<Option<api_models::payments::SdkNextAction>, errors::ApiErrorResponse> {
        let should_run = check
            .should_run(&self.state, &self.platform, self.business_profile.get_id())
            .await?;
        Ok(match should_run {
            true => check
                .execute_check(
                    &self.state,
                    &self.platform,
                    &self.payment_eligibility_data,
                    &self.business_profile,
                )
                .await
                .map(C::transform)?,
            false => None,
        })
    }

    // Run all eligibility checks in sequence, short-circuiting on the first deny.
    // Returns Confirm if no check denies.
    async fn run_all_eligiblity_checks(
        &self,
    ) -> CustomResult<api_models::payments::SdkNextAction, errors::ApiErrorResponse> {
        let sdk_next_action = self
            .run_check(BlockListCheck)
            .await
            .transpose()
            .async_or_else(|| async { self.run_check(CardTestingCheck).await.transpose() })
            .await
            .transpose()?
            .unwrap_or(api_models::payments::SdkNextAction {
                next_action: api_models::payments::NextActionCall::Confirm,
                should_block_confirm: None,
            });
        Ok(sdk_next_action)
    }
}

#[cfg(all(feature = "oltp", feature = "v1"))]
pub async fn payments_submit_eligibility_check(
    state: SessionState,
    platform: domain::Platform,
    req: api_models::payments::PaymentsEligibilityCheckRequest,
    payment_id: id_type::PaymentId,
) -> RouterResponse<api_models::payments::PaymentsEligibilityCheckResponse> {
    let payment_eligibility_data = Box::pin(PaymentEligibilityData::from_request(
        &state, &platform, &req,
    ))
    .await?;
    let profile_id = payment_eligibility_data
        .payment_intent
        .profile_id
        .clone()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("'profile_id' not set in payment intent")?;
    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(platform.get_processor().get_key_store(), &profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;
    let eligibility_handler =
        EligibilityHandler::new(state, platform, payment_eligibility_data, business_profile);
    let sdk_next_action = eligibility_handler.run_all_eligiblity_checks().await?;
    Ok(services::ApplicationResponse::Json(
        api_models::payments::PaymentsEligibilityCheckResponse {
            payment_id,
            sdk_next_action,
        },
    ))
}

#[cfg(all(feature = "oltp", feature = "v1"))]
struct SurchargeCalculationInputs {
    amount: MinorUnit,
    currency: Option<storage_enums::Currency>,
    external_surcharge_strategy: Option<common_enums::SurchargeStrategy>,
    active_attempt_id: String,
    card_iin: Option<String>,
    billing_address: Option<hyperswitch_domain_models::address::Address>,
    payment_method: common_enums::PaymentMethod,
    payment_method_type: Option<common_enums::PaymentMethodType>,
}

#[cfg(all(feature = "oltp", feature = "v1"))]
impl SurchargeCalculationInputs {
    fn from_eligibility_data(
        data: &PaymentEligibilityData,
        req: &api_models::payments::PaymentsEligibilityCheckRequest,
    ) -> Self {
        let pi_billing_address: Option<hyperswitch_domain_models::address::Address> =
            data.payment_intent.billing_details.as_ref().and_then(|b| {
                match b
                    .clone()
                    .deserialize_inner_value(|value| value.parse_value("Address"))
                {
                    Ok(enc) => Some(enc.into_inner()),
                    Err(err) => {
                        logger::warn!(
                            error=?err,
                            "eligibility: failed to deserialize payment_intent billing_details; proceeding without PI billing fallback"
                        );
                        None
                    }
                }
            });
        let req_billing_address: Option<hyperswitch_domain_models::address::Address> = req
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.billing.clone())
            .map(Into::into);
        let billing_address = match req_billing_address {
            Some(req_billing) => Some(req_billing.unify_address(pi_billing_address.as_ref())),
            None => pi_billing_address,
        };
        let card_iin = data
            .payment_method_data
            .as_ref()
            .and_then(domain::EligibilityPaymentMethodData::get_card_iin);
        Self {
            amount: data.payment_intent.amount,
            currency: data.payment_intent.currency,
            external_surcharge_strategy: data.payment_intent.external_surcharge_strategy,
            active_attempt_id: data.payment_intent.active_attempt.get_id().clone(),
            card_iin,
            billing_address,
            payment_method: req.payment_method_type,
            payment_method_type: req.payment_method_subtype,
        }
    }
}

#[cfg(all(feature = "oltp", feature = "v1"))]
async fn previous_connector_surcharge_id(
    state: &SessionState,
    payment_id: &id_type::PaymentId,
    merchant_id: &domain::ProcessorMerchantId,
    attempt_id: &str,
    storage_scheme: domain::ProcessorStorageScheme,
    key_store: &domain::ProcessorKeyStore,
) -> Option<String> {
    match state
        .store
        .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
            payment_id,
            merchant_id,
            attempt_id,
            storage_scheme,
            key_store,
        )
        .await
    {
        Ok(attempt) => attempt
            .external_surcharge_details
            .as_ref()
            .filter(|details| !details.sale_notified)
            .and_then(|details| details.usable_connector_id())
            .map(ToString::to_string),
        Err(err) => {
            logger::warn!(error=?err, "Failed to fetch payment_attempt before surcharge calc; proceeding without previous_id");
            None
        }
    }
}

#[cfg(all(feature = "oltp", feature = "v1"))]
async fn store_external_surcharge_in_redis(
    state: &SessionState,
    payment_id: &id_type::PaymentId,
    merchant_id: &id_type::MerchantId,
    surcharge_details: &hyperswitch_domain_models::router_request_types::ExternalSurchargeDetails,
) -> RouterResult<()> {
    let redis_conn = state
        .store
        .get_redis_conn()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection for surcharge")?;
    let redis_key = payment_id.get_external_surcharge_redis_key(merchant_id);
    redis_conn
        .serialize_and_set_key_with_expiry(
            &redis_key.as_str().into(),
            surcharge_details,
            consts::EXTERNAL_SURCHARGE_TTL,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to store external surcharge in redis")?;
    logger::info!(
        redis_key = %redis_key,
        "eligibility: stored surcharge in Redis"
    );
    Ok(())
}

#[cfg(all(feature = "oltp", feature = "v1"))]
fn build_surcharge_response(
    surcharge_amount: MinorUnit,
    currency: storage_enums::Currency,
    surcharge_percentage: Option<f64>,
) -> api_models::payment_methods::SurchargeDetailsResponse {
    let surcharge_f64 = currency
        .to_currency_base_unit_asf64(surcharge_amount.get_amount_as_i64())
        .unwrap_or_default();
    api_models::payment_methods::SurchargeDetailsResponse {
        surcharge: api_models::payment_methods::SurchargeResponse::Fixed(surcharge_amount),
        tax_on_surcharge: None,
        display_surcharge_amount: surcharge_f64,
        display_tax_on_surcharge_amount: 0.0,
        display_total_surcharge_amount: surcharge_f64,
        surcharge_percentage,
        error_details: None,
    }
}

#[cfg(all(feature = "oltp", feature = "v1"))]
async fn calculate_external_surcharge(
    state: &SessionState,
    platform: &domain::Platform,
    payment_id: &id_type::PaymentId,
    profile_id: &id_type::ProfileId,
    surcharge_connector_id: Option<id_type::MerchantConnectorAccountId>,
    payment_intent: storage::PaymentIntent,
    inputs: SurchargeCalculationInputs,
) -> RouterResult<Option<api_models::payment_methods::SurchargeDetailsResponse>> {
    let processor = platform.get_processor();
    // Fetch + disabled-gate up front; a disabled MCA yields `None` and the tuple
    // match below falls through to the no-op arm without any early return.
    let surcharge_mca = match surcharge_connector_id.as_ref() {
        Some(id) => {
            helpers::fetch_active_surcharge_mca(
                state,
                processor.get_account().get_id(),
                processor.get_key_store(),
                id,
            )
            .await?
        }
        None => None,
    };
    let calculation_result = match (surcharge_mca, inputs.card_iin.clone(), inputs.currency) {
        (Some(surcharge_mca), Some(card_iin), Some(currency)) => {
            match run_external_surcharge_ucs(
                state,
                processor,
                payment_id,
                profile_id,
                surcharge_mca,
                card_iin,
                currency,
                &inputs,
            )
            .await?
            {
                Some(Ok(resp)) => {
                    let surcharge_percentage = resp
                        .surcharge_fee_percent
                        .as_ref()
                        .map(|percent| percent.get_percentage());
                    let response = build_surcharge_response(
                        resp.surcharge_amount,
                        currency,
                        surcharge_percentage,
                    );
                    let cached_result =
                        hyperswitch_domain_models::router_request_types::ExternalSurchargeDetails {
                            surcharge_amount: resp.surcharge_amount,
                            tax_amount: None,
                            payment_method: inputs.payment_method,
                            payment_method_type: inputs.payment_method_type,
                            external_surcharge_id: resp.connector_surcharge_id,
                            surcharge_percentage,
                            // A successful calculation has no connector error details.
                            error_details: None,
                        };
                    Some((cached_result, response, true))
                }
                Some(Err(error)) => {
                    let code = (error.code != hyperswitch_interfaces::consts::NO_ERROR_CODE)
                        .then(|| error.code.clone());
                    let cached_result =
                        hyperswitch_domain_models::router_request_types::ExternalSurchargeDetails {
                            surcharge_amount: MinorUnit::zero(),
                            tax_amount: None,
                            payment_method: inputs.payment_method,
                            payment_method_type: inputs.payment_method_type,
                            external_surcharge_id: error.connector_transaction_id.unwrap_or_else(
                                || common_types::consts::NO_SURCHARGE_ID_FOUND.to_string(),
                            ),
                            surcharge_percentage: None,
                            error_details: Some(common_types::payments::SurchargeErrorDetails {
                                error_code: code.clone(),
                                error_message: Some(error.message.clone()),
                                error_reason: error.reason.clone(),
                            }),
                        };
                    let response =
                        api_models::payment_methods::SurchargeDetailsResponse::connector_error(
                            code,
                            error.message,
                            error.reason,
                        );
                    Some((cached_result, response, false))
                }
                None => None,
            }
        }
        _ => None,
    };
    match calculation_result {
        Some((cached_result, response, external_surcharge_applicable)) => {
            let merchant_id = processor.get_processor_merchant_id();
            let storage_scheme = processor.get_storage_scheme();
            // Overwrite any previous success or error before updating the flag.
            // Confirmation consumes this result and persists it on the attempt.
            store_external_surcharge_in_redis(state, payment_id, &merchant_id, &cached_result)
                .await
                .attach_printable("eligibility: failed to write surcharge result to Redis")?;
            state
                .store
                .update_payment_intent(
                    payment_intent,
                    storage::PaymentIntentUpdate::ExternalSurchargeApplicableUpdate {
                        external_surcharge_applicable,
                        updated_by: storage_scheme.inner().to_string(),
                    },
                    processor.get_key_store(),
                    storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("eligibility: failed to update external_surcharge_applicable")?;
            Ok(Some(response))
        }
        None => Ok(None),
    }
}

// Fire the UCS `surcharge_calculate` gRPC for `payment_id` using the given
// surcharge MCA and return the connector's surcharge amount + id or error details.
// Failures remain non-blocking, but must reach the caller's surcharge error handling
// so eligibility exposes them and replaces any previous cached quote with the error.
#[cfg(all(feature = "oltp", feature = "v1"))]
#[allow(clippy::too_many_arguments)]
async fn run_external_surcharge_ucs(
    state: &SessionState,
    processor: &domain::Processor,
    payment_id: &id_type::PaymentId,
    profile_id: &id_type::ProfileId,
    surcharge_mca: domain::MerchantConnectorAccount,
    card_iin: String,
    currency: storage_enums::Currency,
    inputs: &SurchargeCalculationInputs,
) -> RouterResult<
    Option<
        Result<
            hyperswitch_domain_models::router_response_types::SurchargeCalculationResponseData,
            hyperswitch_domain_models::router_data::ErrorResponse,
        >,
    >,
> {
    let merchant_id = processor.get_processor_merchant_id();
    let storage_scheme = processor.get_storage_scheme();
    let key_store = processor.get_key_store();

    let previous_connector_surcharge_id = previous_connector_surcharge_id(
        state,
        payment_id,
        &merchant_id,
        &inputs.active_attempt_id,
        storage_scheme,
        key_store,
    )
    .await;

    let billing_details = inputs
        .billing_address
        .as_ref()
        .and_then(|addr| addr.address.as_ref());
    let surcharge_data =
        hyperswitch_domain_models::router_request_types::PaymentsSurchargeCalculationData {
            amount: inputs.amount,
            currency,
            postal_code: billing_details.and_then(|det| det.zip.clone()),
            card_iin,
            previous_connector_surcharge_id,
            country: billing_details.and_then(|det| det.country),
            external_surcharge_strategy: inputs.external_surcharge_strategy,
        };
    let connector_name = surcharge_mca.connector_name.clone();
    let mca_type = helpers::MerchantConnectorAccountType::DbVal(Box::new(surcharge_mca));

    match call_unified_connector_service_for_surcharge_calculate(
        state,
        processor,
        mca_type,
        surcharge_data,
        payment_id,
        profile_id,
        connector_name,
    )
    .await
    {
        Ok(resp) => Ok(Some(resp)),
        Err(err) => {
            logger::warn!(
                error=?err,
                "External surcharge calculation failed; proceeding without surcharge"
            );
            Ok(Some(Err(err.current_context().clone().into())))
        }
    }
}

// MIT /confirm has no prior /eligibility call, so compute surcharge inline.
// Best-effort: calculation failures retain error details and confirm proceeds with the original amount.
#[cfg(feature = "v1")]
async fn calculate_mit_external_surcharge(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_intent: &storage::PaymentIntent,
    payment_attempt: &storage::PaymentAttempt,
    payment_method_data: Option<&domain::PaymentMethodData>,
    payment_method_billing: Option<&hyperswitch_domain_models::address::Address>,
) -> Option<common_types::payments::ExternalSurchargeDetails> {
    let surcharge_connector_id = business_profile
        .surcharge_connector_details
        .as_ref()
        .and_then(|details| details.surcharge_connector_id.clone());
    let card_iin = payment_method_data
        .and_then(domain::PaymentMethodData::get_card_iin)
        .or_else(|| {
            payment_attempt
                .payment_method_data
                .as_ref()
                .and_then(|pmd| {
                    pmd.clone()
                        .parse_value::<payments_api::AdditionalPaymentData>(
                            "additional_payment_method_data",
                        )
                        .inspect_err(|err| {
                            logger::warn!(
                                error=?err,
                                "MIT confirm: failed to parse payment_attempt.payment_method_data as AdditionalPaymentData"
                            );
                        })
                        .ok()
                })
                .and_then(|additional| additional.get_additional_card_info())
                .and_then(|card_info| card_info.card_isin)
        });
    let currency = payment_intent.currency;
    let payment_method = payment_attempt.payment_method;
    let payment_method_type = payment_attempt.payment_method_type;
    let profile_id = payment_intent.profile_id.clone();

    // Fetch + disabled-gate up front. A missing id, a disabled MCA, or a fetch
    // error all collapse to `None` so the tuple match below handles them via
    // the no-op arm — no early returns from inside the arm.
    let surcharge_mca = match surcharge_connector_id.as_ref() {
        Some(id) => helpers::fetch_active_surcharge_mca(
            state,
            processor.get_account().get_id(),
            processor.get_key_store(),
            id,
        )
        .await
        .unwrap_or_else(|err| {
            logger::warn!(
                error=?err,
                "MIT confirm: failed to fetch surcharge MCA; proceeding without surcharge"
            );
            None
        }),
        None => None,
    };

    match (
        surcharge_mca,
        card_iin,
        currency,
        payment_method,
        profile_id,
    ) {
        (
            Some(surcharge_mca),
            Some(card_iin),
            Some(currency),
            Some(payment_method),
            Some(profile_id),
        ) => {
            let pi_billing_address: Option<hyperswitch_domain_models::address::Address> =
                payment_intent.billing_details.as_ref().and_then(|billing| {
                    match billing
                        .clone()
                        .deserialize_inner_value(|value| value.parse_value("Address"))
                    {
                        Ok(enc) => Some(enc.into_inner()),
                        Err(err) => {
                            logger::warn!(
                                error=?err,
                                "MIT confirm: failed to deserialize payment_intent billing_details"
                            );
                            None
                        }
                    }
                });
            let billing_address = pi_billing_address
                .map(|address| address.unify_address(payment_method_billing))
                .or_else(|| payment_method_billing.cloned());

            let inputs = SurchargeCalculationInputs {
                amount: payment_intent.amount,
                currency: Some(currency),
                external_surcharge_strategy: payment_intent.external_surcharge_strategy,
                active_attempt_id: payment_attempt.attempt_id.clone(),
                card_iin: None,
                billing_address,
                payment_method,
                payment_method_type,
            };

            let ucs_response = run_external_surcharge_ucs(
                state,
                processor,
                &payment_attempt.payment_id,
                &profile_id,
                surcharge_mca,
                card_iin,
                currency,
                &inputs,
            )
            .await;

            match ucs_response {
                Ok(Some(Ok(resp))) => Some(common_types::payments::ExternalSurchargeDetails {
                    external_surcharge_id: resp.connector_surcharge_id,
                    external_surcharge_amount: resp.surcharge_amount,
                    surcharge_percentage: common_types::payments::ExternalSurchargeDetails::decimal_percentage_from_f64(
                        resp.surcharge_fee_percent
                            .as_ref()
                            .map(|percent| percent.get_percentage()),
                    ),
                    sale_notified: false,
                    error_details: None,
                }),
                Ok(Some(Err(error))) => Some(common_types::payments::ExternalSurchargeDetails {
                    external_surcharge_id: error.connector_transaction_id.unwrap_or_else(|| common_types::consts::NO_SURCHARGE_ID_FOUND.to_string()),
                    external_surcharge_amount: MinorUnit::zero(),
                    surcharge_percentage: None,
                    sale_notified: false,
                    error_details: Some(common_types::payments::SurchargeErrorDetails {
                        error_code: (error.code != hyperswitch_interfaces::consts::NO_ERROR_CODE)
                            .then_some(error.code),
                        error_message: Some(error.message),
                        error_reason: error.reason,
                    }),
                }),
                Ok(None) => None,
                Err(err) => {
                    logger::warn!(
                        error=?err,
                        "MIT confirm: external surcharge calc failed; proceeding without surcharge"
                    );
                    None
                }
            }
        }
        _ => None,
    }
}

#[cfg(all(feature = "oltp", feature = "v1"))]
pub async fn payments_submit_eligibility(
    state: SessionState,
    platform: domain::Platform,
    req: api_models::payments::PaymentsEligibilityRequest,
    payment_id: id_type::PaymentId,
) -> RouterResponse<api_models::payments::PaymentsEligibilityResponse> {
    let eligibility_req: api_models::payments::PaymentsEligibilityCheckRequest = req.into();
    let payment_eligibility_data = Box::pin(PaymentEligibilityData::from_request(
        &state,
        &platform,
        &eligibility_req,
    ))
    .await?;
    let profile_id = payment_eligibility_data
        .payment_intent
        .profile_id
        .clone()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("'profile_id' not set in payment intent")?;
    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(platform.get_processor().get_key_store(), &profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    // Capture surcharge inputs and clone state/platform before the handler takes ownership.
    let surcharge_inputs = SurchargeCalculationInputs::from_eligibility_data(
        &payment_eligibility_data,
        &eligibility_req,
    );
    let surcharge_connector_id = business_profile
        .surcharge_connector_details
        .as_ref()
        .and_then(|details| details.surcharge_connector_id.clone());
    let payment_intent_for_surcharge = payment_eligibility_data.payment_intent.clone();
    let state_for_surcharge = state.clone();
    let platform_for_surcharge = platform.clone();

    // Capture Offer Engine inputs (order amount, currency, customer, card BIN)
    // before the eligibility handler takes ownership of the eligibility data.
    let offer_order_amount = payment_eligibility_data.payment_intent.amount;
    let offer_currency = payment_eligibility_data.payment_intent.currency;
    let offer_customer_id = payment_eligibility_data.payment_intent.customer_id.clone();
    let offer_card_bin = payment_eligibility_data
        .payment_method_data
        .as_ref()
        .and_then(|pmd| pmd.get_offer_card_bin())
        .map(Secret::new);
    // Forward whatever card attributes the request carried; Offer Engine uses
    // them when present and ignores the rest.
    let offer_card = payment_eligibility_data
        .payment_method_data
        .as_ref()
        .and_then(|pmd| pmd.get_card_data());
    let offer_card_network = offer_card.and_then(|card| {
        card.card_network
            .as_ref()
            .map(|network| network.to_string())
    });
    let offer_card_type = offer_card.and_then(|card| card.card_type.clone());
    let offer_bank_code = offer_card.and_then(|card| card.bank_code.clone());
    let offer_card_country = offer_card.and_then(|card| card.card_issuing_country.clone());
    let offer_card_number = offer_card.map(|card| card.card_number.clone());
    let offer_payment_method_type = eligibility_req
        .payment_method_type
        .to_string()
        .to_uppercase();

    let eligibility_handler =
        EligibilityHandler::new(state, platform, payment_eligibility_data, business_profile);
    let sdk_next_action = eligibility_handler.run_all_eligiblity_checks().await?;

    let surcharge_details = match sdk_next_action.next_action {
        api_models::payments::NextActionCall::Deny { .. } => None,
        _ => {
            Box::pin(calculate_external_surcharge(
                &state_for_surcharge,
                &platform_for_surcharge,
                &payment_id,
                &profile_id,
                surcharge_connector_id,
                payment_intent_for_surcharge,
                surcharge_inputs,
            ))
            .await?
        }
    };

    // Offer Engine eligibility: resolve `/list` and, when an offer is selected,
    // store the quote for confirm to validate `/apply` against.
    let (amount_details, offer_details) = resolve_offer_eligibility_details(
        &state_for_surcharge,
        platform_for_surcharge.get_processor(),
        &profile_id,
        &payment_id,
        &sdk_next_action.next_action,
        offer_order_amount,
        offer_currency,
        offer_customer_id.as_ref(),
        offer_payment_method_type,
        offer_card_bin,
        offer_card_network,
        offer_card_type,
        offer_bank_code,
        offer_card_country,
        offer_card_number,
    )
    .await?;

    Ok(services::ApplicationResponse::Json(
        api_models::payments::PaymentsEligibilityResponse {
            payment_id,
            sdk_next_action,
            surcharge_details,
            amount_details,
            offer_details,
        },
    ))
}

/// Resolve Offer Engine eligibility into `(amount_details, offer_details)` for the
/// eligibility response.
///
/// Both are `None` when eligibility is denied, the payment method is not one Offer
/// Engine serves, or Offer Engine is not available. A `/list` failure is failed
/// **open** (logged + metered, payable amount unchanged); `/apply` at confirm stays
/// fail-closed.
#[cfg(all(feature = "oltp", feature = "v1"))]
#[allow(clippy::too_many_arguments)]
async fn resolve_offer_eligibility_details(
    state: &SessionState,
    processor: &domain::Processor,
    profile_id: &id_type::ProfileId,
    payment_id: &id_type::PaymentId,
    next_action: &api_models::payments::NextActionCall,
    order_amount: MinorUnit,
    currency: Option<common_enums::Currency>,
    customer_id: Option<&id_type::CustomerId>,
    payment_method_type: String,
    card_bin: Option<Secret<String>>,
    card_network: Option<String>,
    card_type: Option<String>,
    bank_code: Option<String>,
    card_country: Option<String>,
    card_number: Option<::cards::CardNumber>,
) -> RouterResult<(
    Option<api_models::payments::EligibilityAmountDetails>,
    Option<api_models::payments::EligibilityOfferDetails>,
)> {
    let offer_context = if matches!(
        next_action,
        api_models::payments::NextActionCall::Deny { .. }
    ) || !offer_engine::is_supported_payment_method_type(
        &payment_method_type,
    ) {
        None
    } else {
        // Target config at merchant/org/profile so superposition can override per
        // dimension; falls back to global when no override is configured.
        let offer_dimensions = Dimensions::new()
            .with_processor_merchant_id(processor.get_processor_merchant_id())
            .with_organization_id(processor.get_account().get_org_id().clone())
            .with_profile_id(profile_id.clone());
        let resolved_config =
            match offer_engine::resolve_offer_engine_credential_source(state, &offer_dimensions)
                .await
            {
                offer_engine::OfferEngineCredentialSource::None => None,
                offer_engine::OfferEngineCredentialSource::Application => {
                    offer_engine::OfferEngineCredentialSource::resolve_application_offer_config(
                        state,
                    )
                    .inspect_err(|error| {
                        logger::warn!(
                            ?error,
                            "offer engine: unable to resolve offer config; offers unavailable"
                        )
                    })
                    .ok()
                }
                offer_engine::OfferEngineCredentialSource::Merchant => {
                    offer_engine::OfferEngineCredentialSource::resolve_merchant_offer_config(
                        state,
                        processor.get_account(),
                    )
                    .inspect_err(|error| {
                        logger::warn!(
                            ?error,
                            "offer engine: unable to resolve offer config; offers unavailable"
                        )
                    })
                    .ok()
                }
            };
        resolved_config.zip(currency)
    };

    match offer_context {
        None => Ok((None, None)),
        Some((offer_config, currency)) => {
            let card_alias = match card_number.as_ref() {
                Some(card_number) => match offer_engine::velocity::generate_card_alias(
                    state,
                    processor.get_account(),
                    card_number,
                )
                .await
                {
                    Ok(alias) => Some(alias),
                    Err(error) => {
                        logger::warn!(
                            ?error,
                            "offer velocity: card_alias unavailable; treating offers as unavailable"
                        );
                        return Ok((None, None));
                    }
                },
                None => None,
            };
            let ctx = offer_engine::eligibility::OfferEligibilityContext {
                payment_id: payment_id.clone(),
                order_amount,
                currency,
                customer_id: customer_id.cloned(),
                payment_method_reference: payment_id.get_string_repr().to_string(),
                payment_method_type,
                payment_method: card_network,
                card_bin,
                card_type,
                bank_code,
                card_country,
                card_alias,
            };

            let selected =
                offer_engine::eligibility::run_offer_eligibility(state, offer_config, ctx)
                    .await
                    .unwrap_or_else(|error| {
                        logger::warn!(
                            ?error,
                            "Offer Engine /list failed; proceeding without offers (fail-open)"
                        );
                        metrics::OFFER_ENGINE_LIST_FAILURES.add(1, &[]);
                        None
                    });

            match selected {
                // Enabled but no eligible offer: payable amount unchanged.
                None => Ok((
                    Some(api_models::payments::EligibilityAmountDetails {
                        total_amount: order_amount,
                        net_amount: order_amount,
                        currency,
                    }),
                    Some(api_models::payments::EligibilityOfferDetails::default()),
                )),
                // Eligible offer: store the quote for confirm to validate `/apply`
                // against (keyed by a generated offer_quote_id; TTL kept).
                Some(selected) => {
                    let processor_merchant_id = processor.get_processor_merchant_id();
                    // Issue a unique quote id; confirm echoes it back to apply this offer.
                    let offer_quote_id = common_utils::generate_time_ordered_id("offer_quote");
                    let quotes = HashMap::from([(
                        offer_quote_id.clone(),
                        client_session::OfferQuote {
                            offer_id: selected.offer_id.clone(),
                            offer_amount: selected.offer_amount,
                            currency: selected.currency,
                        },
                    )]);
                    client_session::ClientSessionManager::store_offer_quotes(
                        state,
                        &processor_merchant_id,
                        payment_id,
                        quotes,
                    )
                    .await?;

                    Ok((
                        Some(api_models::payments::EligibilityAmountDetails {
                            total_amount: order_amount,
                            net_amount: order_amount - selected.offer_amount,
                            currency,
                        }),
                        Some(api_models::payments::EligibilityOfferDetails {
                            uplifted_offer_quote_ids: vec![offer_quote_id.clone()],
                            eligible_offers: vec![api_models::payments::EligibleOffer {
                                offer_quote_id,
                                offer_amount: selected.offer_amount,
                                currency: selected.currency,
                                code: selected.code,
                                title: selected.title,
                                description: selected.description,
                            }],
                        }),
                    ))
                }
            }
        }
    }
}

pub trait PaymentMethodChecker<F> {
    fn should_update_in_post_update_tracker(&self) -> bool;
    fn should_update_in_update_tracker(&self) -> bool;
}
#[cfg(feature = "v1")]
impl<F: Clone> PaymentMethodChecker<F> for PaymentData<F> {
    fn should_update_in_post_update_tracker(&self) -> bool {
        let payment_method_type = self
            .payment_intent
            .tax_details
            .as_ref()
            .and_then(|tax_details| tax_details.payment_method_type.as_ref().map(|pmt| pmt.pmt));

        matches!(
            payment_method_type,
            Some(storage_enums::PaymentMethodType::Paypal)
        )
    }

    fn should_update_in_update_tracker(&self) -> bool {
        let payment_method_type = self
            .payment_intent
            .tax_details
            .as_ref()
            .and_then(|tax_details| tax_details.payment_method_type.as_ref().map(|pmt| pmt.pmt));

        matches!(
            payment_method_type,
            Some(storage_enums::PaymentMethodType::ApplePay)
                | Some(storage_enums::PaymentMethodType::GooglePay)
        )
    }
}

pub trait OperationSessionGetters<F> {
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt;
    #[cfg(feature = "v2")]
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt>;
    fn get_payment_intent(&self) -> &storage::PaymentIntent;
    #[cfg(feature = "v2")]
    fn get_client_secret(&self) -> &Option<Secret<String>>;
    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod>;
    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken>;
    fn get_mandate_id(&self) -> Option<&mandates::MandateIds>;
    fn get_address(&self) -> &PaymentAddress;
    fn get_creds_identifier(&self) -> Option<&str>;
    fn get_token(&self) -> Option<&str>;
    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData>;
    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse>;
    fn get_setup_mandate(&self) -> Option<&MandateData>;
    fn get_poll_config(&self) -> Option<router_types::PollConfig>;
    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>;
    fn get_frm_message(&self) -> Option<FraudCheck>;
    fn get_refunds(&self) -> Vec<diesel_refund::Refund>;
    fn get_disputes(&self) -> Vec<storage::Dispute>;
    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization>;
    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>>;
    fn get_recurring_details(&self) -> Option<&RecurringDetails>;
    #[cfg(feature = "v1")]
    fn is_saved_card_cit(&self) -> bool {
        matches!(
            self.get_recurring_details(),
            Some(RecurringDetails::PaymentMethodId(_))
        ) && self.get_payment_intent().off_session == Some(false)
            && self.get_payment_intent().setup_future_usage.is_none()
    }
    // TODO: this should be a mandatory field, should we throw an error instead of returning an Option?
    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId>;
    fn get_currency(&self) -> storage_enums::Currency;
    fn get_amount(&self) -> api::Amount;
    fn get_payment_attempt_connector(&self) -> Option<&str>;
    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address>;
    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData>;
    fn get_sessions_token(&self) -> Vec<api::SessionToken>;
    fn get_token_data(&self) -> Option<&storage::PaymentTokenData>;
    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails>;
    fn get_force_sync(&self) -> Option<bool>;
    #[cfg(feature = "v1")]
    fn get_all_keys_required(&self) -> Option<bool>;
    fn get_capture_method(&self) -> Option<enums::CaptureMethod>;
    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId>;
    #[cfg(feature = "v2")]
    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails>;

    fn get_connector_customer_id(&self) -> Option<String>;

    #[cfg(feature = "v1")]
    fn get_whole_connector_response(&self) -> Option<Secret<String>>;

    #[cfg(feature = "v1")]
    fn get_vault_operation(&self) -> Option<&domain_payments::VaultOperation>;

    #[cfg(feature = "v2")]
    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt>;

    #[cfg(feature = "v2")]
    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>>;

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails>;
    #[cfg(feature = "v1")]
    fn get_click_to_pay_service_details(&self) -> Option<&api_models::payments::CtpServiceDetails>;

    #[cfg(feature = "v1")]
    fn get_is_manual_retry_enabled(&self) -> Option<bool>;

    #[cfg(feature = "v1")]
    fn get_client_session_id(&self) -> Option<id_type::ClientSessionId>;

    #[cfg(feature = "v1")]
    fn get_installment_details(&self) -> Option<&common_types::payments::InstallmentData>;

    #[cfg(feature = "v1")]
    fn get_external_vault_pmd(
        &self,
    ) -> Option<&hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData>;
}

pub trait OperationSessionSetters<F> {
    // Setter functions for PaymentData
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent);
    #[cfg(feature = "v2")]
    fn set_client_secret(&mut self, client_secret: Option<Secret<String>>);
    fn set_payment_attempt(&mut self, payment_attempt: storage::PaymentAttempt);
    /// Store the attempt and intent as they were fetched from the DB.
    fn set_previous_db_records(
        &mut self,
        _attempt: storage::PaymentAttempt,
        _intent: storage::PaymentIntent,
    ) {
    }
    fn set_payment_method_data(&mut self, payment_method_data: Option<domain::PaymentMethodData>);
    fn set_payment_method_token(&mut self, payment_method_token: Option<PaymentMethodToken>);
    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>);
    fn set_payment_method_id_in_attempt(&mut self, payment_method_id: Option<String>);
    fn set_pm_token(&mut self, token: String);
    fn set_token(&mut self, token: String);
    fn set_connector_customer_id(&mut self, customer_id: Option<String>);
    fn push_sessions_token(&mut self, token: api::SessionToken);
    fn set_surcharge_details(&mut self, surcharge_details: Option<types::SurchargeDetails>);
    fn set_merchant_connector_id_in_attempt(
        &mut self,
        merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    );
    fn set_card_network(&mut self, card_network: enums::CardNetwork);
    fn set_co_badged_card_data(
        &mut self,
        debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    );
    #[cfg(feature = "v1")]
    fn set_capture_method_in_attempt(&mut self, capture_method: enums::CaptureMethod);
    #[cfg(feature = "v1")]
    fn set_applied_overrides_in_attempt(
        &mut self,
        applied_overrides: Option<common_types::payments::AppliedOverrides>,
    );
    fn set_frm_message(&mut self, frm_message: FraudCheck);
    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus);
    fn set_authentication_type_in_attempt(
        &mut self,
        authentication_type: Option<enums::AuthenticationType>,
    );
    fn set_document_details_in_intent(
        &mut self,
        document_details: common_utils::crypto::OptionalEncryptableValue,
    );
    fn set_recurring_mandate_payment_data(
        &mut self,
        recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    );
    fn set_mandate_id(&mut self, mandate_id: mandates::MandateIds);
    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    );

    #[cfg(feature = "v1")]
    fn set_setup_future_usage_applied_in_payment_attempt(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    );

    #[cfg(feature = "v1")]
    fn set_straight_through_algorithm_in_payment_attempt(
        &mut self,
        straight_through_algorithm: serde_json::Value,
    );

    #[cfg(feature = "v2")]
    fn set_prerouting_algorithm_in_payment_intent(
        &mut self,
        straight_through_algorithm: storage::PaymentRoutingInfo,
    );

    fn set_connector_in_payment_attempt(&mut self, connector: Option<String>);

    #[cfg(feature = "v1")]
    fn set_account_information_in_attempt(
        &mut self,
        account_information: Option<MerchantConnectorAccountInformation>,
    );

    #[cfg(feature = "v1")]
    fn set_vault_operation(&mut self, vault_operation: domain_payments::VaultOperation);

    #[cfg(feature = "v2")]
    fn set_connector_request_reference_id(&mut self, reference_id: Option<String>);

    fn set_connector_response_reference_id(&mut self, reference_id: Option<String>);

    fn set_vault_session_details(
        &mut self,
        external_vault_session_details: Option<api::VaultDetails>,
    );
    fn set_routing_approach_in_attempt(&mut self, routing_approach: Option<enums::RoutingApproach>);

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        connector_request_reference_id: String,
    );
    #[cfg(feature = "v2")]
    fn set_cancellation_reason(&mut self, cancellation_reason: Option<String>);

    #[cfg(feature = "v1")]
    fn set_external_vault_pmd(
        &mut self,
        external_vault_pmd: Option<
            hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
        >,
    );
}

#[cfg(feature = "v1")]
impl<F: Clone> OperationSessionGetters<F> for PaymentData<F> {
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        &self.payment_attempt
    }

    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        &self.payment_intent
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        self.payment_method_info.as_ref()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        self.payment_method_token.as_ref()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        self.mandate_id.as_ref()
    }

    // what is this address find out and not required remove this
    fn get_address(&self) -> &PaymentAddress {
        &self.address
    }
    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        self.payment_attempt.merchant_connector_id.clone()
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        self.creds_identifier.as_deref()
    }

    fn get_token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        self.multiple_capture_data.as_ref()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        self.payment_link_data.clone()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        self.setup_mandate.as_ref()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        self.poll_config.clone()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        self.authentication.as_ref()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        self.frm_message.clone()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        self.refunds.clone()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        self.disputes.clone()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        self.authorizations.clone()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        self.attempts.clone()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        self.recurring_details.as_ref()
    }

    #[cfg(feature = "v1")]
    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        self.payment_intent.profile_id.as_ref()
    }

    #[cfg(feature = "v2")]
    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        Some(&self.payment_intent.profile_id)
    }

    fn get_currency(&self) -> storage_enums::Currency {
        self.currency
    }

    fn get_amount(&self) -> api::Amount {
        self.amount
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        self.payment_attempt.connector.as_deref()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        self.address.get_payment_method_billing().cloned()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        self.payment_method_data.as_ref()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        self.sessions_token.clone()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        self.token_data.as_ref()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        self.mandate_connector.as_ref()
    }

    fn get_force_sync(&self) -> Option<bool> {
        self.force_sync
    }

    fn get_all_keys_required(&self) -> Option<bool> {
        self.all_keys_required
    }

    fn get_whole_connector_response(&self) -> Option<Secret<String>> {
        self.whole_connector_response.clone()
    }

    #[cfg(feature = "v1")]
    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        self.payment_attempt.get_effective_capture_method()
    }

    #[cfg(feature = "v1")]
    fn get_vault_operation(&self) -> Option<&domain_payments::VaultOperation> {
        self.vault_operation.as_ref()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        self.connector_customer_id.clone()
    }

    fn get_click_to_pay_service_details(&self) -> Option<&api_models::payments::CtpServiceDetails> {
        self.service_details.as_ref()
    }

    fn get_is_manual_retry_enabled(&self) -> Option<bool> {
        self.is_manual_retry_enabled
    }

    fn get_installment_details(&self) -> Option<&common_types::payments::InstallmentData> {
        self.payment_attempt.installment_data.as_ref()
    }

    #[cfg(feature = "v1")]
    fn get_client_session_id(&self) -> Option<id_type::ClientSessionId> {
        self.client_session_id.clone()
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        self.vault_session_details.clone()
    }

    fn get_external_vault_pmd(
        &self,
    ) -> Option<&hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData>
    {
        self.external_vault_pmd.as_ref()
    }
}

#[cfg(feature = "v1")]
impl<F: Clone> OperationSessionSetters<F> for PaymentData<F> {
    // Setters Implementation
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent) {
        self.payment_intent = payment_intent;
    }

    fn set_payment_attempt(&mut self, payment_attempt: storage::PaymentAttempt) {
        self.payment_attempt = payment_attempt;
    }

    fn set_previous_db_records(
        &mut self,
        attempt: storage::PaymentAttempt,
        intent: storage::PaymentIntent,
    ) {
        self.previous_db_records = (attempt, intent);
    }

    fn set_payment_method_data(&mut self, payment_method_data: Option<domain::PaymentMethodData>) {
        self.payment_method_data = payment_method_data;
    }

    fn set_payment_method_token(&mut self, payment_method_token: Option<PaymentMethodToken>) {
        self.payment_method_token = payment_method_token;
    }

    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>) {
        self.payment_method_info = payment_method_info;
    }

    fn set_payment_method_id_in_attempt(&mut self, payment_method_id: Option<String>) {
        self.payment_attempt.payment_method_id = payment_method_id;
    }

    fn set_pm_token(&mut self, token: String) {
        self.pm_token = Some(token);
    }

    fn set_token(&mut self, token: String) {
        self.token = Some(token);
    }

    fn set_connector_customer_id(&mut self, customer_id: Option<String>) {
        self.connector_customer_id = customer_id;
    }

    fn push_sessions_token(&mut self, token: api::SessionToken) {
        self.sessions_token.push(token);
    }

    fn set_surcharge_details(&mut self, surcharge_details: Option<types::SurchargeDetails>) {
        self.surcharge_details = surcharge_details;
    }

    fn set_merchant_connector_id_in_attempt(
        &mut self,
        merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    ) {
        self.payment_attempt.merchant_connector_id = merchant_connector_id;
    }

    fn set_card_network(&mut self, card_network: enums::CardNetwork) {
        match &mut self.payment_method_data {
            Some(domain::PaymentMethodData::Card(card)) => {
                logger::debug!("Setting card network: {:?}", card_network);
                card.card_network = Some(card_network);
            }
            Some(domain::PaymentMethodData::Wallet(wallet_data)) => match wallet_data {
                hyperswitch_domain_models::payment_method_data::WalletData::ApplePay(wallet) => {
                    logger::debug!("Setting Apple Pay card network: {:?}", card_network);
                    wallet.payment_method.network = card_network.to_string();
                }
                _ => {
                    logger::debug!("Wallet type does not support setting card network.");
                }
            },
            _ => {
                logger::warn!("Payment method data does not support setting card network.");
            }
        }
    }

    fn set_co_badged_card_data(
        &mut self,
        debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    ) {
        let co_badged_card_data =
            api_models::payment_methods::CoBadgedCardData::from(debit_routing_output);
        let card_type = debit_routing_output
            .card_type
            .clone()
            .to_string()
            .to_uppercase();
        if let Some(domain::PaymentMethodData::Card(card)) = &mut self.payment_method_data {
            card.co_badged_card_data = Some(co_badged_card_data);
            card.card_type = Some(card_type);
            logger::debug!("set co-badged card data in payment method data");
        };
    }

    #[cfg(feature = "v1")]
    fn set_capture_method_in_attempt(&mut self, capture_method: enums::CaptureMethod) {
        self.payment_attempt.capture_method = Some(capture_method);
    }

    #[cfg(feature = "v1")]
    fn set_applied_overrides_in_attempt(
        &mut self,
        applied_overrides: Option<common_types::payments::AppliedOverrides>,
    ) {
        self.payment_attempt.applied_overrides = applied_overrides;
    }

    fn set_frm_message(&mut self, frm_message: FraudCheck) {
        self.frm_message = Some(frm_message);
    }

    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus) {
        self.payment_intent.status = status;
    }

    fn set_authentication_type_in_attempt(
        &mut self,
        authentication_type: Option<enums::AuthenticationType>,
    ) {
        self.payment_attempt.authentication_type = authentication_type;
    }

    fn set_document_details_in_intent(
        &mut self,
        document_details: common_utils::crypto::OptionalEncryptableValue,
    ) {
        self.payment_intent.customer_details = document_details;
    }

    fn set_recurring_mandate_payment_data(
        &mut self,
        recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    ) {
        self.recurring_mandate_payment_data = Some(recurring_mandate_payment_data);
    }

    fn set_mandate_id(&mut self, mandate_id: mandates::MandateIds) {
        self.mandate_id = Some(mandate_id);
    }

    #[cfg(feature = "v1")]
    fn set_setup_future_usage_applied_in_payment_attempt(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_attempt.setup_future_usage_applied = Some(setup_future_usage);
    }

    #[cfg(feature = "v1")]
    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_intent.setup_future_usage = Some(setup_future_usage);
    }

    #[cfg(feature = "v2")]
    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_intent.setup_future_usage = setup_future_usage;
    }

    #[cfg(feature = "v1")]
    fn set_straight_through_algorithm_in_payment_attempt(
        &mut self,
        straight_through_algorithm: serde_json::Value,
    ) {
        self.payment_attempt.straight_through_algorithm = Some(straight_through_algorithm);
    }

    fn set_connector_in_payment_attempt(&mut self, connector: Option<String>) {
        self.payment_attempt.connector = connector;
    }

    fn set_account_information_in_attempt(
        &mut self,
        account_information: Option<MerchantConnectorAccountInformation>,
    ) {
        self.payment_attempt.account_information = account_information;
    }

    fn set_vault_operation(&mut self, vault_operation: domain_payments::VaultOperation) {
        self.vault_operation = Some(vault_operation);
    }

    fn set_vault_session_details(&mut self, vault_session_details: Option<api::VaultDetails>) {
        self.vault_session_details = vault_session_details;
    }

    fn set_routing_approach_in_attempt(
        &mut self,
        routing_approach: Option<enums::RoutingApproach>,
    ) {
        self.payment_attempt.routing_approach = routing_approach;
    }

    fn set_connector_response_reference_id(&mut self, reference_id: Option<String>) {
        self.payment_attempt.connector_response_reference_id = reference_id;
    }

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        connector_request_reference_id: String,
    ) {
        self.payment_attempt.connector_request_reference_id = Some(connector_request_reference_id);
    }

    fn set_external_vault_pmd(
        &mut self,
        external_vault_pmd: Option<
            hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
        >,
    ) {
        self.external_vault_pmd = external_vault_pmd;
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionGetters<F> for PaymentIntentData<F> {
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        todo!()
    }
    #[cfg(feature = "v2")]
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt> {
        todo!()
    }

    fn get_client_secret(&self) -> &Option<Secret<String>> {
        &self.client_secret
    }

    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        &self.payment_intent
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        todo!()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        todo!()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        todo!()
    }

    // what is this address find out and not required remove this
    fn get_address(&self) -> &PaymentAddress {
        todo!()
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        None
    }

    fn get_token(&self) -> Option<&str> {
        todo!()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        todo!()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        todo!()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        todo!()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        todo!()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        todo!()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        todo!()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        todo!()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        todo!()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        todo!()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        todo!()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        todo!()
    }

    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        Some(&self.payment_intent.profile_id)
    }

    fn get_currency(&self) -> storage_enums::Currency {
        self.payment_intent.amount_details.currency
    }

    fn get_amount(&self) -> api::Amount {
        todo!()
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        todo!()
    }

    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        todo!()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        self.connector_customer_id.clone()
    }

    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails> {
        todo!()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        todo!()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        todo!()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        self.sessions_token.clone()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        todo!()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        todo!()
    }

    fn get_force_sync(&self) -> Option<bool> {
        todo!()
    }

    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        todo!()
    }

    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt> {
        todo!();
    }

    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>> {
        None
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        self.vault_session_details.clone()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionSetters<F> for PaymentIntentData<F> {
    fn set_prerouting_algorithm_in_payment_intent(
        &mut self,
        straight_through_algorithm: storage::PaymentRoutingInfo,
    ) {
        self.payment_intent.prerouting_algorithm = Some(straight_through_algorithm);
    }
    // Setters Implementation
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent) {
        self.payment_intent = payment_intent;
    }
    fn set_client_secret(&mut self, client_secret: Option<Secret<String>>) {
        self.client_secret = client_secret;
    }
    fn set_payment_attempt(&mut self, _payment_attempt: storage::PaymentAttempt) {
        todo!()
    }

    fn set_payment_method_data(&mut self, _payment_method_data: Option<domain::PaymentMethodData>) {
        todo!()
    }

    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>) {
        todo!()
    }

    fn set_payment_method_token(&mut self, _payment_method_token: Option<PaymentMethodToken>) {
        todo!()
    }

    fn set_payment_method_id_in_attempt(&mut self, _payment_method_id: Option<String>) {
        todo!()
    }

    fn set_card_network(&mut self, card_network: enums::CardNetwork) {
        todo!()
    }

    fn set_co_badged_card_data(
        &mut self,
        debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    ) {
        todo!()
    }

    fn set_pm_token(&mut self, _token: String) {
        todo!()
    }

    fn set_token(&mut self, token: String) {
        todo!()
    }

    fn set_connector_customer_id(&mut self, customer_id: Option<String>) {
        self.connector_customer_id = customer_id;
    }

    fn push_sessions_token(&mut self, token: api::SessionToken) {
        self.sessions_token.push(token);
    }

    fn set_surcharge_details(&mut self, _surcharge_details: Option<types::SurchargeDetails>) {
        todo!()
    }

    fn set_merchant_connector_id_in_attempt(
        &mut self,
        merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    ) {
        todo!()
    }

    fn set_frm_message(&mut self, _frm_message: FraudCheck) {
        todo!()
    }

    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus) {
        self.payment_intent.status = status;
    }

    fn set_authentication_type_in_attempt(
        &mut self,
        _authentication_type: Option<enums::AuthenticationType>,
    ) {
        todo!()
    }

    fn set_document_details_in_intent(
        &mut self,
        _document_details: common_utils::crypto::OptionalEncryptableValue,
    ) {
        todo!()
    }

    fn set_recurring_mandate_payment_data(
        &mut self,
        _recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    ) {
        todo!()
    }

    fn set_mandate_id(&mut self, _mandate_id: mandates::MandateIds) {
        todo!()
    }

    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_intent.setup_future_usage = setup_future_usage;
    }

    fn set_connector_in_payment_attempt(&mut self, _connector: Option<String>) {
        todo!()
    }

    fn set_connector_request_reference_id(&mut self, reference_id: Option<String>) {
        todo!()
    }

    fn set_connector_response_reference_id(&mut self, reference_id: Option<String>) {
        todo!()
    }

    fn set_vault_session_details(&mut self, vault_session_details: Option<api::VaultDetails>) {
        self.vault_session_details = vault_session_details;
    }

    fn set_routing_approach_in_attempt(
        &mut self,
        routing_approach: Option<enums::RoutingApproach>,
    ) {
        todo!()
    }

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        connector_request_reference_id: String,
    ) {
        todo!()
    }

    fn set_cancellation_reason(&mut self, cancellation_reason: Option<String>) {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionGetters<F> for PaymentConfirmData<F> {
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        &self.payment_attempt
    }
    #[cfg(feature = "v2")]
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt> {
        todo!()
    }
    fn get_client_secret(&self) -> &Option<Secret<String>> {
        todo!()
    }

    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        &self.payment_intent
    }

    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails> {
        self.merchant_connector_details.clone()
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        todo!()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        todo!()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        todo!()
    }

    fn get_address(&self) -> &PaymentAddress {
        &self.payment_address
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        None
    }

    fn get_token(&self) -> Option<&str> {
        todo!()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        todo!()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        todo!()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        todo!()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        todo!()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        todo!()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        todo!()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        todo!()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        todo!()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        todo!()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        todo!()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        todo!()
    }

    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        Some(&self.payment_intent.profile_id)
    }

    fn get_currency(&self) -> storage_enums::Currency {
        self.payment_intent.amount_details.currency
    }

    fn get_amount(&self) -> api::Amount {
        todo!()
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        self.payment_attempt.connector.as_deref()
    }

    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        self.payment_attempt.merchant_connector_id.clone()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        todo!()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        todo!()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        self.payment_method_data.as_ref()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        todo!()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        todo!()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        todo!()
    }

    fn get_force_sync(&self) -> Option<bool> {
        todo!()
    }

    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        todo!()
    }

    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt> {
        Some(&self.payment_attempt)
    }

    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>> {
        self.get_payment_intent()
            .prerouting_algorithm
            .clone()
            .and_then(|pre_routing_algorithm| pre_routing_algorithm.pre_routing_results)
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionSetters<F> for PaymentConfirmData<F> {
    #[cfg(feature = "v2")]
    fn set_prerouting_algorithm_in_payment_intent(
        &mut self,
        straight_through_algorithm: storage::PaymentRoutingInfo,
    ) {
        self.payment_intent.prerouting_algorithm = Some(straight_through_algorithm);
    }
    // Setters Implementation
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent) {
        self.payment_intent = payment_intent;
    }
    fn set_client_secret(&mut self, client_secret: Option<Secret<String>>) {
        todo!()
    }
    fn set_payment_attempt(&mut self, payment_attempt: storage::PaymentAttempt) {
        self.payment_attempt = payment_attempt;
    }

    fn set_payment_method_data(&mut self, _payment_method_data: Option<domain::PaymentMethodData>) {
        todo!()
    }

    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>) {
        todo!()
    }

    fn set_payment_method_token(&mut self, _payment_method_token: Option<PaymentMethodToken>) {
        todo!()
    }

    fn set_payment_method_id_in_attempt(&mut self, _payment_method_id: Option<String>) {
        todo!()
    }

    fn set_pm_token(&mut self, _token: String) {
        todo!()
    }

    fn set_token(&mut self, token: String) {
        todo!()
    }

    fn set_connector_customer_id(&mut self, _customer_id: Option<String>) {
        // TODO: handle this case. Should we add connector_customer_id in paymentConfirmData?
    }

    fn push_sessions_token(&mut self, _token: api::SessionToken) {
        todo!()
    }

    fn set_card_network(&mut self, card_network: enums::CardNetwork) {
        todo!()
    }

    fn set_co_badged_card_data(
        &mut self,
        debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    ) {
        todo!()
    }

    fn set_surcharge_details(&mut self, _surcharge_details: Option<types::SurchargeDetails>) {
        todo!()
    }

    #[track_caller]
    fn set_merchant_connector_id_in_attempt(
        &mut self,
        merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    ) {
        self.payment_attempt.merchant_connector_id = merchant_connector_id;
    }

    fn set_frm_message(&mut self, _frm_message: FraudCheck) {
        todo!()
    }

    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus) {
        self.payment_intent.status = status;
    }

    fn set_authentication_type_in_attempt(
        &mut self,
        _authentication_type: Option<enums::AuthenticationType>,
    ) {
        todo!()
    }

    fn set_document_details_in_intent(
        &mut self,
        _document_details: common_utils::crypto::OptionalEncryptableValue,
    ) {
        todo!()
    }

    fn set_recurring_mandate_payment_data(
        &mut self,
        _recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    ) {
        todo!()
    }

    fn set_mandate_id(&mut self, _mandate_id: mandates::MandateIds) {
        todo!()
    }

    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_intent.setup_future_usage = setup_future_usage;
    }

    fn set_connector_in_payment_attempt(&mut self, connector: Option<String>) {
        self.payment_attempt.connector = connector;
    }

    fn set_connector_request_reference_id(&mut self, reference_id: Option<String>) {
        self.payment_attempt.connector_request_reference_id = reference_id;
    }

    fn set_connector_response_reference_id(&mut self, reference_id: Option<String>) {
        self.payment_attempt.connector_response_reference_id = reference_id;
    }

    fn set_vault_session_details(
        &mut self,
        external_vault_session_details: Option<api::VaultDetails>,
    ) {
        todo!()
    }

    fn set_routing_approach_in_attempt(
        &mut self,
        routing_approach: Option<enums::RoutingApproach>,
    ) {
        todo!()
    }

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        connector_request_reference_id: String,
    ) {
        todo!()
    }

    fn set_cancellation_reason(&mut self, cancellation_reason: Option<String>) {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionGetters<F> for PaymentStatusData<F> {
    #[track_caller]
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        &self.payment_attempt
    }
    #[cfg(feature = "v2")]
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt> {
        todo!()
    }
    fn get_client_secret(&self) -> &Option<Secret<String>> {
        todo!()
    }
    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        &self.payment_intent
    }

    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails> {
        self.merchant_connector_details.clone()
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        todo!()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        todo!()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        todo!()
    }

    fn get_address(&self) -> &PaymentAddress {
        &self.payment_address
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        None
    }

    fn get_token(&self) -> Option<&str> {
        todo!()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        todo!()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        todo!()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        todo!()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        todo!()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        todo!()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        todo!()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        todo!()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        todo!()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        todo!()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        todo!()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        todo!()
    }

    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        Some(&self.payment_intent.profile_id)
    }

    fn get_currency(&self) -> storage_enums::Currency {
        self.payment_intent.amount_details.currency
    }

    fn get_amount(&self) -> api::Amount {
        todo!()
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        todo!()
    }

    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        todo!()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        todo!()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        todo!()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        todo!()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        todo!()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        todo!()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        todo!()
    }

    fn get_force_sync(&self) -> Option<bool> {
        todo!()
    }

    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        todo!()
    }

    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt> {
        Some(&self.payment_attempt)
    }

    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>> {
        None
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionSetters<F> for PaymentStatusData<F> {
    #[cfg(feature = "v2")]
    fn set_prerouting_algorithm_in_payment_intent(
        &mut self,
        straight_through_algorithm: storage::PaymentRoutingInfo,
    ) {
        self.payment_intent.prerouting_algorithm = Some(straight_through_algorithm);
    }
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent) {
        self.payment_intent = payment_intent;
    }
    fn set_client_secret(&mut self, client_secret: Option<Secret<String>>) {
        todo!()
    }
    fn set_payment_attempt(&mut self, payment_attempt: storage::PaymentAttempt) {
        self.payment_attempt = payment_attempt;
    }

    fn set_payment_method_data(&mut self, _payment_method_data: Option<domain::PaymentMethodData>) {
        todo!()
    }

    fn set_payment_method_token(&mut self, _payment_method_token: Option<PaymentMethodToken>) {
        todo!()
    }

    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>) {
        todo!()
    }

    fn set_payment_method_id_in_attempt(&mut self, _payment_method_id: Option<String>) {
        todo!()
    }

    fn set_card_network(&mut self, card_network: enums::CardNetwork) {
        todo!()
    }

    fn set_co_badged_card_data(
        &mut self,
        debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    ) {
        todo!()
    }

    fn set_pm_token(&mut self, _token: String) {
        todo!()
    }

    fn set_token(&mut self, token: String) {
        todo!()
    }

    fn set_connector_customer_id(&mut self, _customer_id: Option<String>) {
        // TODO: handle this case. Should we add connector_customer_id in paymentConfirmData?
    }

    fn push_sessions_token(&mut self, _token: api::SessionToken) {
        todo!()
    }

    fn set_surcharge_details(&mut self, _surcharge_details: Option<types::SurchargeDetails>) {
        todo!()
    }

    #[track_caller]
    fn set_merchant_connector_id_in_attempt(
        &mut self,
        merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    ) {
        todo!()
    }

    fn set_frm_message(&mut self, _frm_message: FraudCheck) {
        todo!()
    }

    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus) {
        self.payment_intent.status = status;
    }

    fn set_authentication_type_in_attempt(
        &mut self,
        _authentication_type: Option<enums::AuthenticationType>,
    ) {
        todo!()
    }

    fn set_document_details_in_intent(
        &mut self,
        _document_details: common_utils::crypto::OptionalEncryptableValue,
    ) {
        todo!()
    }

    fn set_recurring_mandate_payment_data(
        &mut self,
        _recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    ) {
        todo!()
    }

    fn set_mandate_id(&mut self, _mandate_id: mandates::MandateIds) {
        todo!()
    }

    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_intent.setup_future_usage = setup_future_usage;
    }

    fn set_connector_in_payment_attempt(&mut self, connector: Option<String>) {
        self.payment_attempt.connector = connector;
    }

    fn set_connector_request_reference_id(&mut self, reference_id: Option<String>) {
        todo!()
    }

    fn set_connector_response_reference_id(&mut self, reference_id: Option<String>) {
        todo!()
    }

    fn set_vault_session_details(
        &mut self,
        external_vault_session_details: Option<api::VaultDetails>,
    ) {
        todo!()
    }
    fn set_routing_approach_in_attempt(
        &mut self,
        routing_approach: Option<enums::RoutingApproach>,
    ) {
        todo!()
    }

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        connector_request_reference_id: String,
    ) {
        todo!()
    }

    fn set_cancellation_reason(&mut self, cancellation_reason: Option<String>) {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionGetters<F> for PaymentCaptureData<F> {
    #[track_caller]
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        &self.payment_attempt
    }
    #[cfg(feature = "v2")]
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt> {
        todo!()
    }
    fn get_client_secret(&self) -> &Option<Secret<String>> {
        todo!()
    }
    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        &self.payment_intent
    }

    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails> {
        todo!()
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        todo!()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        todo!()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        todo!()
    }

    // what is this address find out and not required remove this
    fn get_address(&self) -> &PaymentAddress {
        todo!()
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        None
    }

    fn get_token(&self) -> Option<&str> {
        todo!()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        todo!()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        todo!()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        todo!()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        todo!()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        todo!()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        todo!()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        todo!()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        todo!()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        todo!()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        todo!()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        todo!()
    }

    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        Some(&self.payment_intent.profile_id)
    }

    fn get_currency(&self) -> storage_enums::Currency {
        self.payment_intent.amount_details.currency
    }

    fn get_amount(&self) -> api::Amount {
        todo!()
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        todo!()
    }

    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        todo!()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        todo!()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        todo!()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        todo!()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        todo!()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        todo!()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        todo!()
    }

    fn get_force_sync(&self) -> Option<bool> {
        todo!()
    }

    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        todo!()
    }

    #[cfg(feature = "v2")]
    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt> {
        Some(&self.payment_attempt)
    }

    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>> {
        None
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionSetters<F> for PaymentCaptureData<F> {
    #[cfg(feature = "v2")]
    fn set_prerouting_algorithm_in_payment_intent(
        &mut self,
        straight_through_algorithm: storage::PaymentRoutingInfo,
    ) {
        self.payment_intent.prerouting_algorithm = Some(straight_through_algorithm);
    }
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent) {
        self.payment_intent = payment_intent;
    }
    fn set_client_secret(&mut self, client_secret: Option<Secret<String>>) {
        todo!()
    }
    fn set_payment_attempt(&mut self, payment_attempt: storage::PaymentAttempt) {
        self.payment_attempt = payment_attempt;
    }

    fn set_payment_method_data(&mut self, _payment_method_data: Option<domain::PaymentMethodData>) {
        todo!()
    }

    fn set_payment_method_token(&mut self, _payment_method_token: Option<PaymentMethodToken>) {
        todo!()
    }

    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>) {
        todo!()
    }

    fn set_payment_method_id_in_attempt(&mut self, _payment_method_id: Option<String>) {
        todo!()
    }

    fn set_card_network(&mut self, card_network: enums::CardNetwork) {
        todo!()
    }

    fn set_co_badged_card_data(
        &mut self,
        debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    ) {
        todo!()
    }

    fn set_pm_token(&mut self, _token: String) {
        todo!()
    }

    fn set_token(&mut self, token: String) {
        todo!()
    }

    fn set_connector_customer_id(&mut self, _customer_id: Option<String>) {
        // TODO: handle this case. Should we add connector_customer_id in paymentConfirmData?
    }

    fn push_sessions_token(&mut self, _token: api::SessionToken) {
        todo!()
    }

    fn set_surcharge_details(&mut self, _surcharge_details: Option<types::SurchargeDetails>) {
        todo!()
    }

    #[track_caller]
    fn set_merchant_connector_id_in_attempt(
        &mut self,
        merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    ) {
        todo!()
    }

    fn set_frm_message(&mut self, _frm_message: FraudCheck) {
        todo!()
    }

    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus) {
        self.payment_intent.status = status;
    }

    fn set_authentication_type_in_attempt(
        &mut self,
        _authentication_type: Option<enums::AuthenticationType>,
    ) {
        todo!()
    }

    fn set_document_details_in_intent(
        &mut self,
        _document_details: common_utils::crypto::OptionalEncryptableValue,
    ) {
        todo!()
    }

    fn set_recurring_mandate_payment_data(
        &mut self,
        _recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    ) {
        todo!()
    }

    fn set_mandate_id(&mut self, _mandate_id: mandates::MandateIds) {
        todo!()
    }

    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        self.payment_intent.setup_future_usage = setup_future_usage;
    }

    fn set_connector_in_payment_attempt(&mut self, connector: Option<String>) {
        todo!()
    }

    fn set_connector_request_reference_id(&mut self, reference_id: Option<String>) {
        todo!()
    }

    fn set_connector_response_reference_id(&mut self, reference_id: Option<String>) {
        todo!()
    }

    fn set_vault_session_details(
        &mut self,
        external_vault_session_details: Option<api::VaultDetails>,
    ) {
        todo!()
    }

    fn set_routing_approach_in_attempt(
        &mut self,
        routing_approach: Option<enums::RoutingApproach>,
    ) {
        todo!()
    }

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        connector_request_reference_id: String,
    ) {
        todo!()
    }

    fn set_cancellation_reason(&mut self, cancellation_reason: Option<String>) {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionGetters<F> for PaymentAttemptListData<F> {
    #[track_caller]
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        todo!()
    }
    #[cfg(feature = "v2")]
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt> {
        &self.payment_attempt_list
    }
    fn get_client_secret(&self) -> &Option<Secret<String>> {
        todo!()
    }
    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        todo!()
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        todo!()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        todo!()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        todo!()
    }

    // what is this address find out and not required remove this
    fn get_address(&self) -> &PaymentAddress {
        todo!()
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        None
    }

    fn get_token(&self) -> Option<&str> {
        todo!()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        todo!()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        todo!()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        todo!()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        todo!()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        todo!()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        todo!()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        todo!()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        todo!()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        todo!()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        todo!()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        todo!()
    }

    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        todo!()
    }

    fn get_currency(&self) -> storage_enums::Currency {
        todo!()
    }

    fn get_amount(&self) -> api::Amount {
        todo!()
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        todo!()
    }

    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        todo!()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        todo!()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        todo!()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        todo!()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        todo!()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        todo!()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        todo!()
    }

    fn get_force_sync(&self) -> Option<bool> {
        todo!()
    }

    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        todo!()
    }

    #[cfg(feature = "v2")]
    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt> {
        todo!()
    }

    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>> {
        None
    }
    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails> {
        todo!()
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionGetters<F> for PaymentCancelData<F> {
    #[track_caller]
    fn get_payment_attempt(&self) -> &storage::PaymentAttempt {
        &self.payment_attempt
    }
    fn list_payments_attempts(&self) -> &Vec<storage::PaymentAttempt> {
        todo!()
    }
    fn get_client_secret(&self) -> &Option<Secret<String>> {
        todo!()
    }
    fn get_payment_intent(&self) -> &storage::PaymentIntent {
        &self.payment_intent
    }

    fn get_merchant_connector_details(
        &self,
    ) -> Option<common_types::domain::MerchantConnectorAuthDetails> {
        todo!()
    }

    fn get_payment_method_info(&self) -> Option<&domain::PaymentMethod> {
        todo!()
    }

    fn get_payment_method_token(&self) -> Option<&PaymentMethodToken> {
        todo!()
    }

    fn get_mandate_id(&self) -> Option<&mandates::MandateIds> {
        todo!()
    }

    // what is this address find out and not required remove this
    fn get_address(&self) -> &PaymentAddress {
        todo!()
    }

    fn get_creds_identifier(&self) -> Option<&str> {
        None
    }

    fn get_token(&self) -> Option<&str> {
        todo!()
    }

    fn get_multiple_capture_data(&self) -> Option<&types::MultipleCaptureData> {
        todo!()
    }

    fn get_payment_link_data(&self) -> Option<api_models::payments::PaymentLinkResponse> {
        todo!()
    }

    fn get_setup_mandate(&self) -> Option<&MandateData> {
        todo!()
    }

    fn get_poll_config(&self) -> Option<router_types::PollConfig> {
        todo!()
    }

    fn get_authentication(
        &self,
    ) -> Option<&hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore>
    {
        todo!()
    }

    fn get_frm_message(&self) -> Option<FraudCheck> {
        todo!()
    }

    fn get_refunds(&self) -> Vec<diesel_refund::Refund> {
        todo!()
    }

    fn get_disputes(&self) -> Vec<storage::Dispute> {
        todo!()
    }

    fn get_authorizations(&self) -> Vec<diesel_models::authorization::Authorization> {
        todo!()
    }

    fn get_attempts(&self) -> Option<Vec<storage::PaymentAttempt>> {
        todo!()
    }

    fn get_recurring_details(&self) -> Option<&RecurringDetails> {
        todo!()
    }

    fn get_payment_intent_profile_id(&self) -> Option<&id_type::ProfileId> {
        todo!()
    }

    fn get_currency(&self) -> storage_enums::Currency {
        todo!()
    }

    fn get_amount(&self) -> api::Amount {
        todo!()
    }

    fn get_payment_attempt_connector(&self) -> Option<&str> {
        todo!()
    }

    fn get_merchant_connector_id_in_attempt(&self) -> Option<id_type::MerchantConnectorAccountId> {
        todo!()
    }

    fn get_connector_customer_id(&self) -> Option<String> {
        todo!()
    }

    fn get_billing_address(&self) -> Option<hyperswitch_domain_models::address::Address> {
        todo!()
    }

    fn get_payment_method_data(&self) -> Option<&domain::PaymentMethodData> {
        todo!()
    }

    fn get_sessions_token(&self) -> Vec<api::SessionToken> {
        todo!()
    }

    fn get_token_data(&self) -> Option<&storage::PaymentTokenData> {
        todo!()
    }

    fn get_mandate_connector(&self) -> Option<&MandateConnectorDetails> {
        todo!()
    }

    fn get_force_sync(&self) -> Option<bool> {
        todo!()
    }

    fn get_capture_method(&self) -> Option<enums::CaptureMethod> {
        todo!()
    }

    fn get_optional_payment_attempt(&self) -> Option<&storage::PaymentAttempt> {
        None
    }

    fn get_pre_routing_result(
        &self,
    ) -> Option<HashMap<enums::PaymentMethodType, domain::PreRoutingConnectorChoice>> {
        None
    }

    fn get_optional_external_vault_session_details(&self) -> Option<api::VaultDetails> {
        todo!()
    }
}

#[cfg(feature = "v2")]
impl<F: Clone> OperationSessionSetters<F> for PaymentCancelData<F> {
    fn set_payment_intent(&mut self, payment_intent: storage::PaymentIntent) {
        self.payment_intent = payment_intent;
    }

    fn set_client_secret(&mut self, _client_secret: Option<Secret<String>>) {
        todo!()
    }

    fn set_payment_attempt(&mut self, payment_attempt: storage::PaymentAttempt) {
        self.payment_attempt = payment_attempt;
    }

    fn set_payment_method_data(&mut self, _payment_method_data: Option<domain::PaymentMethodData>) {
        todo!()
    }

    fn set_payment_method_token(&mut self, _payment_method_token: Option<PaymentMethodToken>) {
        todo!()
    }

    fn set_payment_method_info(&mut self, payment_method_info: Option<domain::PaymentMethod>) {
        todo!()
    }

    fn set_payment_method_id_in_attempt(&mut self, _payment_method_id: Option<String>) {
        todo!()
    }

    fn set_pm_token(&mut self, _token: String) {
        !todo!()
    }

    fn set_token(&mut self, token: String) {
        todo!()
    }

    fn set_connector_customer_id(&mut self, _customer_id: Option<String>) {
        // TODO: handle this case. Should we add connector_customer_id in PaymentCancelData?
    }

    fn push_sessions_token(&mut self, _token: api::SessionToken) {
        todo!()
    }

    fn set_surcharge_details(&mut self, _surcharge_details: Option<types::SurchargeDetails>) {
        todo!()
    }

    fn set_merchant_connector_id_in_attempt(
        &mut self,
        _merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    ) {
        todo!()
    }

    fn set_card_network(&mut self, _card_network: enums::CardNetwork) {
        todo!()
    }

    fn set_co_badged_card_data(
        &mut self,
        _debit_routing_output: &api_models::open_router::DebitRoutingOutput,
    ) {
        todo!()
    }

    fn set_frm_message(&mut self, _frm_message: FraudCheck) {
        todo!()
    }

    fn set_payment_intent_status(&mut self, status: storage_enums::IntentStatus) {
        self.payment_intent.status = status;
    }

    fn set_authentication_type_in_attempt(
        &mut self,
        _authentication_type: Option<enums::AuthenticationType>,
    ) {
        todo!()
    }

    fn set_document_details_in_intent(
        &mut self,
        _document_details: common_utils::crypto::OptionalEncryptableValue,
    ) {
        todo!()
    }

    fn set_recurring_mandate_payment_data(
        &mut self,
        _recurring_mandate_payment_data:
            hyperswitch_domain_models::router_data::RecurringMandatePaymentData,
    ) {
        todo!()
    }

    fn set_mandate_id(&mut self, _mandate_id: mandates::MandateIds) {
        todo!()
    }

    fn set_setup_future_usage_in_payment_intent(
        &mut self,
        setup_future_usage: storage_enums::FutureUsage,
    ) {
        todo!()
    }

    fn set_prerouting_algorithm_in_payment_intent(
        &mut self,
        prerouting_algorithm: storage::PaymentRoutingInfo,
    ) {
        self.payment_intent.prerouting_algorithm = Some(prerouting_algorithm);
    }

    fn set_connector_in_payment_attempt(&mut self, _connector: Option<String>) {
        todo!()
    }

    fn set_connector_request_reference_id(&mut self, _reference_id: Option<String>) {
        todo!()
    }

    fn set_connector_response_reference_id(&mut self, _reference_id: Option<String>) {
        todo!()
    }

    fn set_vault_session_details(
        &mut self,
        _external_vault_session_details: Option<api::VaultDetails>,
    ) {
        todo!()
    }

    fn set_routing_approach_in_attempt(
        &mut self,
        _routing_approach: Option<enums::RoutingApproach>,
    ) {
        todo!()
    }

    fn set_connector_request_reference_id_in_payment_attempt(
        &mut self,
        _connector_request_reference_id: String,
    ) {
        todo!()
    }

    fn set_cancellation_reason(&mut self, cancellation_reason: Option<String>) {
        self.payment_attempt.cancellation_reason = cancellation_reason;
    }
}

#[derive(Debug, Clone)]
pub struct PaymentIntentStateMetadataExt(pub common_payments_types::PaymentIntentStateMetadata);

impl From<common_payments_types::PaymentIntentStateMetadata> for PaymentIntentStateMetadataExt {
    fn from(meta: common_payments_types::PaymentIntentStateMetadata) -> Self {
        Self(meta)
    }
}

#[cfg(feature = "v1")]
impl PaymentIntentStateMetadataExt {
    pub async fn update_intent_state_metadata_for_refund(
        self,
        state: &SessionState,
        processor: &domain::Processor,
        payment_intent: payments::PaymentIntent,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        let db = state.store.clone();
        let key_store = processor.get_key_store().clone();
        let merchant_account = processor.get_account().clone();
        // Update payment_intent for the refund's payment_id
        // Calculate total_refunded_amount based on all succeeded refunds for that payment_id
        let all_refunds_for_payment = db
            .find_refund_by_payment_id_processor_merchant_id(
                &payment_intent.payment_id,
                merchant_account.get_id(),
                merchant_account.storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable_lazy(|| {
                format!(
                    "Failed to fetch refunds for payment_id: {:?}",
                    payment_intent.payment_id
                )
            })?;

        let total_refunded_amount: i64 = all_refunds_for_payment
            .iter()
            .filter(|r| r.refund_status.is_success())
            .map(|r| r.refund_amount.get_amount_as_i64())
            .sum();

        let current_state = payment_intent
            .state_metadata
            .clone()
            .unwrap_or_default()
            .with_total_refunded_amount(MinorUnit::new(total_refunded_amount));

        let domain_update = payments::payment_intent::PaymentIntentUpdate::StateMetadataUpdate {
            state_metadata: current_state.clone(),
            updated_by: merchant_account.storage_scheme.to_string(),
        };

        db.update_payment_intent(
            payment_intent.clone(),
            domain_update,
            &key_store,
            processor.get_storage_scheme(),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to update payment intent with total_refunded_amount")?;

        Ok(())
    }

    pub async fn update_intent_state_metadata_for_dispute(
        self,
        state: &SessionState,
        platform: &domain::Platform,
        payment_intent: payments::PaymentIntent,
        dispute: &diesel_models::dispute::Dispute,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        let db = state.store.clone();
        let key_store = platform.get_processor().get_key_store().clone();
        let merchant_account = platform.get_processor().get_account().clone();
        let dispute_clone = dispute.clone();
        let total_disputed_amount = payment_intent
            .state_metadata
            .clone()
            .unwrap_or_default()
            .total_disputed_amount
            .map(|amount| amount + dispute_clone.dispute_amount)
            .or(Some(dispute_clone.dispute_amount));

        if let Some(disputed_amount) = total_disputed_amount {
            let current_state = payment_intent
                .state_metadata
                .clone()
                .unwrap_or_default()
                .with_total_disputed_amount(disputed_amount);

            let domain_update =
                payments::payment_intent::PaymentIntentUpdate::StateMetadataUpdate {
                    state_metadata: current_state,
                    updated_by: merchant_account.storage_scheme.to_string(),
                };

            db.update_payment_intent(
                payment_intent,
                domain_update,
                &key_store,
                platform.get_processor().get_storage_scheme(),
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update payment_intent.state metadata")?;
        }
        Ok(())
    }
}
