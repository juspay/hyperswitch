//! Gateway abstraction for incoming webhook processing.

use api_models::webhooks::{IncomingWebhookEvent, ObjectReferenceId};
use async_trait::async_trait;
use common_enums::{ExecutionMode, ExecutionPath};
use common_utils::{errors::ReportSwitchExt, ext_traits::Encode};
use error_stack::ResultExt;
use external_services::grpc_client::LineageIds;
use hyperswitch_domain_models::api::WebhookResponse;
use hyperswitch_interfaces::webhooks::{
    IncomingWebhookRequestDetails, WebhookContext, WebhookResourceData,
};
use hyperswitch_masking::{ErasedMaskSerialize, Secret};
use router_env::{logger, tracing::Instrument};
use unified_connector_service_client::payments as payments_grpc;

#[cfg(feature = "v1")]
use crate::core::payments::helpers::MerchantConnectorAccountType;
use crate::{
    consts,
    core::{
        configs::dimension_state,
        errors::{self, utils::ConnectorErrorExt, RouterResult},
        metrics,
        unified_connector_service::{
            self, build_unified_connector_service_auth_metadata,
            build_webhook_secrets_from_merchant_connector_account,
            transformers::build_handle_event_request,
        },
        webhooks::{
            incoming::get_payment_attempt_from_object_reference_id, utils as webhook_utils,
            MERCHANT_ID,
        },
    },
    routes::SessionState,
    services::connector_integration_interface::ConnectorEnum,
    types::{api::IncomingWebhook, domain, transformers::ForeignTryFrom},
    utils as helper_utils,
};

/// JSON bytes of the webhook resource. `Direct` is the connector-native shape
/// (parsed by the connector); `UnifiedConnectorService` is a UCS `EventContent`
/// (consumed directly by downstream PSync).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum WebhookContent {
    Direct(Vec<u8>),
    UnifiedConnectorService(Vec<u8>),
}

impl WebhookContent {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Direct(b) | Self::UnifiedConnectorService(b) => b,
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Direct(b) | Self::UnifiedConnectorService(b) => b,
        }
    }
}

/// Outcome of a single inbound-webhook processing run.
pub enum WebhookOutcome {
    Skipped {
        reference: Option<ObjectReferenceId>,
        event_type: IncomingWebhookEvent,
        masked_log_payload: common_utils::pii::SecretSerdeValue,
        ack_response: WebhookResponse<serde_json::Value>,
    },
    Processed {
        reference: ObjectReferenceId,
        event_type: IncomingWebhookEvent,
        source_verified: bool,
        content: WebhookContent,
        /// Full decoded body bytes for the gateway's connector. Direct path sets
        /// this to the decoded body so that downstream connector calls
        /// (get_dispute_details, get_webhook_mandate_details, etc.) see the
        /// structured payload they expect.
        decoded_body: Option<Vec<u8>>,
        /// Pre-fetched resource data (e.g. PaymentAttempt for payment events).
        /// Carried forward so downstream flows can reuse it instead of
        /// issuing an additional DB round-trip.
        webhook_resource_data: Box<Option<WebhookResourceData>>,
        masked_log_payload: common_utils::pii::SecretSerdeValue,
        merchant_connector_account: Box<domain::MerchantConnectorAccount>,
        ack_response: WebhookResponse<serde_json::Value>,
    },
}

impl WebhookOutcome {
    pub fn event_type(&self) -> IncomingWebhookEvent {
        match self {
            Self::Skipped { event_type, .. } | Self::Processed { event_type, .. } => *event_type,
        }
    }

    pub fn reference(&self) -> Option<&ObjectReferenceId> {
        match self {
            Self::Skipped { reference, .. } => reference.as_ref(),
            Self::Processed { reference, .. } => Some(reference),
        }
    }
}

#[derive(Clone)]
pub struct WebhookGatewayContext {
    pub state: SessionState,
    pub platform: domain::Platform,
    pub connector: ConnectorEnum,
    pub connector_name: String,
    /// `None` when the webhook URL identifies the connector by name only;
    /// resolved post-decode from the parsed object reference in that case.
    pub merchant_connector_account: Option<domain::MerchantConnectorAccount>,
    pub execution_path: ExecutionPath,
    pub execution_mode: ExecutionMode,
    pub ucs_reference: Option<payments_grpc::EventReference>,
    pub ucs_event_type: Option<IncomingWebhookEvent>,
}

#[async_trait]
pub trait IncomingWebhookGateway: Send + Sync {
    async fn execute(
        &self,
        request: &IncomingWebhookRequestDetails<'_>,
        ctx: &WebhookGatewayContext,
    ) -> RouterResult<WebhookOutcome>;
}

pub enum FilterDecision {
    Skip,
    Proceed,
}

impl FilterDecision {
    pub async fn evaluate(event_type: IncomingWebhookEvent, ctx: &WebhookGatewayContext) -> Self {
        use std::str::FromStr;
        let supported = !matches!(event_type, IncomingWebhookEvent::EventNotSupported);
        let enabled = {
            match common_enums::connector_enums::Connector::from_str(&ctx.connector_name) {
                Ok(connector_enum) => {
                    let dimensions = dimension_state::Dimensions::new()
                        .with_processor_merchant_id(
                            ctx.platform.get_processor().get_processor_merchant_id(),
                        )
                        .with_provider_merchant_id(
                            ctx.platform.get_provider().get_provider_merchant_id(),
                        );
                    !webhook_utils::is_webhook_event_disabled(
                        &ctx.state,
                        connector_enum,
                        &dimensions,
                        &event_type,
                    )
                    .await
                }
                Err(_) => false,
            }
        };
        let flow: api_models::webhooks::WebhookFlow = event_type.into();
        let return_response = matches!(flow, api_models::webhooks::WebhookFlow::ReturnResponse);

        if supported && enabled && !return_response {
            Self::Proceed
        } else {
            Self::Skip
        }
    }
}

// Classifies the webhook via UCS `ParseEvent` before UCS/Direct routing.
// Returns `None` on any UCS error which causes downstream routing to use the Hyperswitch (Direct) gateway.
pub async fn get_webhook_event_details_from_ucs(
    state: &SessionState,
    platform: &domain::Platform,
    connector: ConnectorEnum,
    connector_name: &str,
    merchant_connector_account: Option<&domain::MerchantConnectorAccount>,
    request: &IncomingWebhookRequestDetails<'_>,
    execution_mode: ExecutionMode,
) -> (
    Option<payments_grpc::EventReference>,
    Option<IncomingWebhookEvent>,
) {
    let client = match state.grpc_client.unified_connector_service_client.as_ref() {
        Some(client) => client.clone(),
        None => return (None, None),
    };

    let ctx = WebhookGatewayContext {
        state: state.clone(),
        platform: platform.clone(),
        connector,
        connector_name: connector_name.to_string(),
        merchant_connector_account: merchant_connector_account.cloned(),
        execution_path: ExecutionPath::Direct,
        execution_mode,
        ucs_reference: None,
        ucs_event_type: None,
    };

    let parse_request = match payments_grpc::EventServiceParseRequest::foreign_try_from(request)
        .inspect_err(|error| {
            logger::debug!(?error, "Failed to build UCS ParseEvent request");
        }) {
        Ok(parse_request) => parse_request,
        Err(_) => return (None, None),
    };

    let parse_auth = match build_ucs_auth_metadata(&ctx, None).inspect_err(|error| {
        logger::debug!(?error, "Failed to build UCS auth metadata");
    }) {
        Ok(parse_auth) => parse_auth,
        Err(_) => return (None, None),
    };

    let parse_headers = build_ucs_headers_builder(&ctx, None, execution_mode);

    let parse_response = match unified_connector_service::ucs_webhook_logging_wrapper(
        state,
        connector_name.to_string(),
        "EventServiceParseEvent",
        parse_request,
        parse_headers,
        |request, headers| async move {
            client
                .incoming_webhook_parse_event(request, parse_auth, headers)
                .await
                .change_context(errors::ApiErrorResponse::WebhookProcessingFailure)
                .attach_printable("UCS ParseEvent call failed during webhook probe")
                .map(|response| response.into_inner())
        },
    )
    .await
    .inspect_err(|error| {
        logger::debug!(?error, "UCS ParseEvent failed");
    }) {
        Ok(parse_response) => parse_response,
        Err(_) => return (None, None),
    };

    let event_type = parse_response
        .event_type
        .map(IncomingWebhookEvent::from_ucs_event_type);

    (parse_response.reference, event_type)
}

pub struct DirectIncomingWebhookGateway;

#[async_trait]
impl IncomingWebhookGateway for DirectIncomingWebhookGateway {
    async fn execute(
        &self,
        request: &IncomingWebhookRequestDetails<'_>,
        ctx: &WebhookGatewayContext,
    ) -> RouterResult<WebhookOutcome> {
        let decoded_body = ctx
            .connector
            .decode_webhook_body(
                request,
                ctx.platform.get_processor().get_account().get_id(),
                ctx.merchant_connector_account
                    .as_ref()
                    .and_then(|mca| mca.connector_webhook_details.clone()),
                &ctx.connector_name,
            )
            .await
            .switch()
            .attach_printable("Failed to decode incoming webhook body")?;

        let decoded_request = IncomingWebhookRequestDetails {
            method: request.method.clone(),
            uri: request.uri.clone(),
            headers: request.headers,
            query_params: request.query_params.clone(),
            body: &decoded_body,
        };

        let reference = ctx
            .connector
            .get_webhook_object_reference_id(&decoded_request)
            .ok();

        // Pre-fetch resource data (payment attempt for PaymentId references) so
        // event-type classification has context and downstream flows can reuse it
        // without an extra DB round-trip.
        let webhook_resource_data =
            build_webhook_resource_data(&ctx.state, &ctx.platform, reference.as_ref()).await?;
        let webhook_context = webhook_resource_data.as_ref().map(WebhookContext::from);

        // Error on failed event-type identification (parity with main branch).
        let event_type = match ctx
            .connector
            .get_webhook_event_type(&decoded_request, webhook_context.as_ref())
            .allow_webhook_event_type_not_found(
                ctx.state
                    .conf
                    .webhooks
                    .ignore_error
                    .event_type
                    .unwrap_or(true),
            )
            .switch()
            .attach_printable("Could not find event type in incoming webhook body")?
        {
            Some(et) => et,
            None => {
                metrics::WEBHOOK_EVENT_TYPE_IDENTIFICATION_FAILURE_COUNT.add(
                    1,
                    router_env::metric_attributes!(
                        (
                            MERCHANT_ID,
                            ctx.platform.get_processor().get_account().get_id().clone()
                        ),
                        ("connector", ctx.connector_name.to_string())
                    ),
                );
                return Err(error_stack::report!(
                    errors::ApiErrorResponse::WebhookProcessingFailure
                )
                .attach_printable("Failed to identify event type in incoming webhook body"));
            }
        };
        let mut mca = None;
        let ack_creds = match reference {
            Some(ref reference) => {
                mca = resolve_mca(ctx, reference).await.ok();
                mca.clone().map(|mca| mca.connector_account_details.clone())
            }
            None => ctx
                .merchant_connector_account
                .as_ref()
                .map(|m| m.connector_account_details.clone()),
        };

        let ack_response = ctx
            .connector
            .get_webhook_api_response(&decoded_request, None, ack_creds)
            .switch()
            .attach_printable("Failed to build webhook ack via connector")?;

        let outcome = match FilterDecision::evaluate(event_type, ctx).await {
            FilterDecision::Skip => {
                let masked_log_payload = if matches!(
                    event_type,
                    IncomingWebhookEvent::EndpointVerification
                ) {
                    match ctx.connector.get_webhook_resource_object(&decoded_request) {
                            Ok(resource_object) => Secret::new(
                                resource_object.masked_serialize().unwrap_or_else(|error| {
                                    logger::warn!(
                                        ?error,
                                        "Failed to mask-serialize endpoint-verification webhook resource object for logging"
                                    );
                                    serde_json::Value::Null
                                }),
                            ),
                            Err(error) => {
                                logger::warn!(
                                    ?error,
                                    "Failed to extract endpoint-verification webhook resource object for logging"
                                );
                                Secret::new(serde_json::Value::Null)
                            }
                        }
                } else {
                    Secret::new(serde_json::Value::Null)
                };

                WebhookOutcome::Skipped {
                    reference,
                    event_type,
                    masked_log_payload,
                    ack_response,
                }
            }
            FilterDecision::Proceed => {
                let reference = reference.ok_or_else(|| {
                    error_stack::report!(errors::ApiErrorResponse::WebhookResourceNotFound)
                        .attach_printable(
                            "Could not find object reference id in incoming webhook body",
                        )
                })?;

                let mca = mca.ok_or_else(|| {
                    error_stack::report!(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to resolve merchant connector account details")
                })?;

                let source_verified =
                    verify_webhook_source_via_connector(ctx, &decoded_request, &mca).await?;
                let resource_object = ctx
                    .connector
                    .get_webhook_resource_object(&decoded_request)
                    .switch()
                    .attach_printable("Failed to extract webhook resource object")?;
                let bytes = serde_json::to_vec(&resource_object)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to encode webhook resource object")?;
                let masked_log_payload =
                    Secret::new(resource_object.masked_serialize().unwrap_or_else(|error| {
                        logger::warn!(
                            ?error,
                            "Failed to mask-serialize webhook resource object for logging"
                        );
                        serde_json::Value::Null
                    }));

                WebhookOutcome::Processed {
                    reference,
                    event_type,
                    source_verified,
                    content: WebhookContent::Direct(bytes),
                    decoded_body: Some(decoded_body.to_vec()),
                    webhook_resource_data: Box::new(webhook_resource_data),
                    masked_log_payload,
                    merchant_connector_account: Box::new(mca),
                    ack_response,
                }
            }
        };

        Ok(outcome)
    }
}

/// Two-phase UCS flow: `ParseEvent` (pre-credential) then `HandleEvent`.
pub struct UcsIncomingWebhookGateway;

#[async_trait]
impl IncomingWebhookGateway for UcsIncomingWebhookGateway {
    async fn execute(
        &self,
        request: &IncomingWebhookRequestDetails<'_>,
        ctx: &WebhookGatewayContext,
    ) -> RouterResult<WebhookOutcome> {
        let client = ctx
            .state
            .grpc_client
            .unified_connector_service_client
            .as_ref()
            .ok_or_else(|| {
                error_stack::report!(errors::ApiErrorResponse::WebhookProcessingFailure)
                    .attach_printable("UCS client is not configured")
            })?
            .clone();

        let connector_name = ctx.connector_name.clone();
        let merchant_event_id = build_merchant_event_id(ctx);

        let reference = match ctx.ucs_reference.as_ref() {
            Some(r) => event_reference_to_object_ref(r)?,
            None => None,
        };
        let event_type = ctx
            .ucs_event_type
            .unwrap_or(IncomingWebhookEvent::EventNotSupported);

        let outcome = match FilterDecision::evaluate(event_type, ctx).await {
            // No HandleEvent call for a filtered event, so the connector builds the ack here.
            FilterDecision::Skip => WebhookOutcome::Skipped {
                reference,
                event_type,
                masked_log_payload: Secret::new(serde_json::Value::Null),
                ack_response: ctx
                    .connector
                    .get_webhook_api_response(
                        request,
                        None,
                        ctx.merchant_connector_account
                            .as_ref()
                            .map(|mca| mca.connector_account_details.clone()),
                    )
                    .switch()
                    .attach_printable("Failed to build webhook ack via connector")?,
            },
            FilterDecision::Proceed => {
                let reference = reference.ok_or_else(|| {
                    error_stack::report!(errors::ApiErrorResponse::WebhookResourceNotFound)
                        .attach_printable(
                            "UCS ParseEvent produced no object reference for a non-filtered event",
                        )
                })?;
                let mca = resolve_mca(ctx, &reference).await?;
                #[cfg(feature = "v1")]
                let webhook_secrets = build_webhook_secrets_from_merchant_connector_account(
                    &MerchantConnectorAccountType::DbVal(Box::new(mca.clone())),
                )
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "Failed to resolve webhook secrets from merchant connector account",
                )?;
                #[cfg(feature = "v2")]
                let webhook_secrets = build_webhook_secrets_from_merchant_connector_account(
                    &domain::MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(
                        Box::new(mca.clone()),
                    ),
                )
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "Failed to resolve webhook secrets from merchant connector account",
                )?;

                let event_context = build_event_context(ctx, &reference).await;

                let handle_request = build_handle_event_request(
                    request,
                    webhook_secrets,
                    event_context,
                    merchant_event_id.clone(),
                )
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to build UCS EventServiceHandleRequest")?;
                let handle_auth = build_ucs_auth_metadata(ctx, Some(&mca))?;
                let handle_headers = build_ucs_headers_builder(ctx, Some(&mca), ctx.execution_mode);
                let handle_client = client.clone();
                let handle_response = unified_connector_service::ucs_webhook_logging_wrapper(
                    &ctx.state,
                    connector_name.clone(),
                    "EventServiceHandleEvent",
                    handle_request,
                    handle_headers,
                    |request, headers| async move {
                        handle_client
                            .incoming_webhook_handle_event(request, handle_auth, headers)
                            .await
                            .change_context(errors::ApiErrorResponse::WebhookProcessingFailure)
                            .attach_printable("UCS HandleEvent call failed")
                            .map(|response| response.into_inner())
                    },
                )
                .await?;

                let event_content = handle_response.event_content.ok_or_else(|| {
                    error_stack::report!(errors::ApiErrorResponse::WebhookProcessingFailure)
                        .attach_printable(
                            "UCS HandleEvent returned no event_content for a non-filtered event",
                        )
                })?;
                let bytes = event_content
                    .encode_to_vec()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to encode unified event content")?;
                let masked_log_payload =
                    Secret::new(event_content.masked_serialize().unwrap_or_else(|error| {
                        logger::warn!(
                            ?error,
                            "Failed to mask-serialize unified event content for logging"
                        );
                        serde_json::Value::Null
                    }));

                let ack_response = match handle_response.event_ack_response {
                    Some(ack) => ucs_ack_to_webhook_response(ack)?,
                    None => ctx
                        .connector
                        .get_webhook_api_response(
                            request,
                            None,
                            Some(mca.connector_account_details.clone()),
                        )
                        .switch()
                        .attach_printable("Failed to build webhook ack via connector")?,
                };

                WebhookOutcome::Processed {
                    reference,
                    event_type,
                    source_verified: handle_response.source_verified,
                    content: WebhookContent::UnifiedConnectorService(bytes),
                    // UCS uses the raw request body — no decoded_body needed.
                    decoded_body: None,
                    // UCS path does not pre-fetch resource data; the downstream
                    // flow will fetch it on demand.
                    webhook_resource_data: Box::new(None),
                    masked_log_payload,
                    merchant_connector_account: Box::new(mca),
                    ack_response,
                }
            }
        };

        Ok(outcome)
    }
}

pub async fn execute_incoming_webhook_gateway(
    ctx: &WebhookGatewayContext,
    request: &IncomingWebhookRequestDetails<'_>,
) -> RouterResult<WebhookOutcome> {
    match ctx.execution_path {
        ExecutionPath::Direct => DirectIncomingWebhookGateway.execute(request, ctx).await,
        ExecutionPath::UnifiedConnectorService => {
            UcsIncomingWebhookGateway.execute(request, ctx).await
        }
        ExecutionPath::ShadowUnifiedConnectorService => {
            let direct_result = DirectIncomingWebhookGateway.execute(request, ctx).await;
            let primary_snapshot = WebhookShadowSnapshot::from_result(&direct_result);
            spawn_shadow_ucs_run(ctx, request, primary_snapshot);
            direct_result
        }
    }
}

fn spawn_shadow_ucs_run(
    ctx: &WebhookGatewayContext,
    request: &IncomingWebhookRequestDetails<'_>,
    primary_snapshot: WebhookShadowSnapshot,
) {
    let mut inner_ctx = ctx.clone();
    inner_ctx.execution_path = ExecutionPath::UnifiedConnectorService;
    inner_ctx.execution_mode = ExecutionMode::Shadow;

    let request_owned = OwnedRequestDetails::from(request);

    tokio::spawn(
        async move {
            let request_ref = request_owned.borrow();
            let shadow_result = UcsIncomingWebhookGateway
                .execute(&request_ref, &inner_ctx)
                .await;
            if let Err(error) = shadow_result.as_ref() {
                logger::warn!(?error, "UCS shadow webhook run failed");
            }
            let shadow_snapshot = WebhookShadowSnapshot::from_result(&shadow_result);
            let merchant_id = inner_ctx
                .merchant_connector_account
                .as_ref()
                .map(|mca| mca.merchant_id.clone());
            report_shadow_diff(
                &inner_ctx.state,
                &inner_ctx.connector_name,
                &primary_snapshot,
                &shadow_snapshot,
                merchant_id,
            )
            .await;
        }
        .in_current_span(),
    );
}

struct OwnedRequestDetails {
    method: http::Method,
    uri: http::Uri,
    headers: actix_web::http::header::HeaderMap,
    body: Vec<u8>,
    query_params: String,
}

impl From<&IncomingWebhookRequestDetails<'_>> for OwnedRequestDetails {
    fn from(req: &IncomingWebhookRequestDetails<'_>) -> Self {
        Self {
            method: req.method.clone(),
            uri: req.uri.clone(),
            headers: req.headers.clone(),
            body: req.body.to_vec(),
            query_params: req.query_params.clone(),
        }
    }
}

impl OwnedRequestDetails {
    fn borrow(&self) -> IncomingWebhookRequestDetails<'_> {
        IncomingWebhookRequestDetails {
            method: self.method.clone(),
            uri: self.uri.clone(),
            headers: &self.headers,
            body: self.body.as_slice(),
            query_params: self.query_params.clone(),
        }
    }
}

#[derive(Debug, serde::Serialize)]
struct WebhookShadowSnapshot {
    variant: &'static str,
    event_type: Option<IncomingWebhookEvent>,
    source_verified: Option<bool>,
    content_kind: Option<&'static str>,
    reference: Option<ObjectReferenceId>,
    error: Option<String>,
}

impl WebhookShadowSnapshot {
    fn from_result(result: &RouterResult<WebhookOutcome>) -> Self {
        match result {
            Ok(outcome) => Self::from(outcome),
            Err(error) => Self {
                variant: "error",
                event_type: None,
                source_verified: None,
                content_kind: None,
                reference: None,
                error: Some(format!("{error:?}")),
            },
        }
    }
}

impl From<&WebhookOutcome> for WebhookShadowSnapshot {
    fn from(outcome: &WebhookOutcome) -> Self {
        match outcome {
            WebhookOutcome::Skipped {
                event_type,
                reference,
                ..
            } => Self {
                variant: "skipped",
                event_type: Some(*event_type),
                source_verified: None,
                content_kind: None,
                reference: reference.clone(),
                error: None,
            },
            WebhookOutcome::Processed {
                event_type,
                source_verified,
                content,
                reference,
                ..
            } => Self {
                variant: "processed",
                event_type: Some(*event_type),
                source_verified: Some(*source_verified),
                content_kind: Some(match content {
                    WebhookContent::Direct(_) => "direct",
                    WebhookContent::UnifiedConnectorService(_) => "unified_connector_service",
                }),
                reference: Some(reference.clone()),
                error: None,
            },
        }
    }
}

async fn report_shadow_diff(
    state: &SessionState,
    connector_name: &str,
    primary: &WebhookShadowSnapshot,
    shadow: &WebhookShadowSnapshot,
    merchant_id: Option<common_utils::id_type::MerchantId>,
) {
    logger::info!(
        primary_event_type = ?primary.event_type,
        shadow_event_type = ?shadow.event_type,
        event_type_match = primary.event_type == shadow.event_type,
        primary_source_verified = ?primary.source_verified,
        shadow_source_verified = ?shadow.source_verified,
        "Webhook shadow diff",
    );

    use hyperswitch_interfaces::{
        api_client::ApiClientWrapper, helpers::GetComparisonServiceConfig,
    };
    if let Some(config) = state.get_comparison_service_config() {
        let webhook_flow_name = primary.event_type.map(|event_type| {
            let flow: api_models::webhooks::WebhookFlow = event_type.into();
            format!("webhook_{}", flow.to_string().to_lowercase())
        });

        hyperswitch_interfaces::helpers::serialize_webhook_outcome_and_send_to_comparison_service(
            state,
            primary,
            shadow,
            config,
            connector_name.to_string(),
            state.get_request_id_str(),
            merchant_id.as_ref(),
            webhook_flow_name,
        )
        .await;
    }
}

async fn resolve_mca(
    ctx: &WebhookGatewayContext,
    reference: &ObjectReferenceId,
) -> RouterResult<domain::MerchantConnectorAccount> {
    match ctx.merchant_connector_account.as_ref() {
        Some(mca) => Ok(mca.clone()),
        None => {
            Box::pin(helper_utils::get_mca_from_object_reference_id(
                &ctx.state,
                reference.clone(),
                &ctx.platform,
                &ctx.connector_name,
            ))
            .await
        }
    }
}

async fn build_webhook_resource_data(
    state: &SessionState,
    platform: &domain::Platform,
    reference: Option<&ObjectReferenceId>,
) -> RouterResult<Option<WebhookResourceData>> {
    match reference {
        Some(reference @ ObjectReferenceId::PaymentId(_)) => {
            let payment_attempt = get_payment_attempt_from_object_reference_id(
                state,
                reference.clone(),
                platform.get_processor(),
            )
            .await?;
            Ok(Some(WebhookResourceData::Payment { payment_attempt }))
        }
        _ => Ok(None),
    }
}

/// Source verification for the Direct and UAS paths. UCS returns its own
/// `source_verified` flag from `HandleEvent`.
pub(super) async fn verify_webhook_source_via_connector(
    ctx: &WebhookGatewayContext,
    request: &IncomingWebhookRequestDetails<'_>,
    mca: &domain::MerchantConnectorAccount,
) -> RouterResult<bool> {
    use std::str::FromStr;

    let connector_enum = api_models::enums::Connector::from_str(&ctx.connector_name)
        .change_context(errors::ApiErrorResponse::InvalidDataValue {
            field_name: "connector".into(),
        })
        .attach_printable_lazy(|| {
            format!("unable to parse connector name {:?}", ctx.connector_name)
        })?;

    let requires_external_source_verification = ctx
        .state
        .conf
        .webhook_source_verification_call
        .connectors_with_webhook_source_verification_call
        .contains(&connector_enum);

    if requires_external_source_verification {
        webhook_utils::verify_webhook_source_verification_call(
            ctx.connector.clone(),
            &ctx.state,
            &ctx.platform,
            mca.clone(),
            &ctx.connector_name,
            request,
        )
        .await
        .or_else(|error| match error.current_context() {
            errors::ConnectorError::WebhookSourceVerificationFailed => {
                logger::error!(?error, "Source Verification Failed");
                Ok(false)
            }
            _ => Err(error),
        })
        .switch()
        .attach_printable("There was an issue in incoming webhook source verification")
    } else {
        ctx.connector
            .clone()
            .verify_webhook_source(
                request,
                ctx.platform.get_processor().get_account().get_id(),
                mca.connector_webhook_details.clone(),
                mca.connector_account_details.clone(),
                &ctx.connector_name,
            )
            .await
            .or_else(|error| match error.current_context() {
                hyperswitch_interfaces::errors::ConnectorError::WebhookSourceVerificationFailed => {
                    logger::error!(?error, "Source Verification Failed");
                    Ok(false)
                }
                _ => Err(error),
            })
            .switch()
            .attach_printable("There was an issue in incoming webhook source verification")
    }
}

/// `mca = None` → routing-only metadata for `ParseEvent` (pre-credential).
fn build_ucs_auth_metadata(
    ctx: &WebhookGatewayContext,
    mca: Option<&domain::MerchantConnectorAccount>,
) -> RouterResult<external_services::grpc_client::unified_connector_service::ConnectorAuthMetadata>
{
    match mca {
        Some(mca) => {
            #[cfg(feature = "v1")]
            let auth_metadata = build_unified_connector_service_auth_metadata(
                MerchantConnectorAccountType::DbVal(Box::new(mca.clone())),
                ctx.platform.get_processor().get_account().get_id(),
                ctx.connector_name.to_string(),
                None,
            );
            #[cfg(feature = "v2")]
            let auth_metadata = build_unified_connector_service_auth_metadata(
                domain::MerchantConnectorAccountTypeDetails::MerchantConnectorAccount(Box::new(
                    mca.clone(),
                )),
                ctx.platform.get_processor().get_account().get_id(),
                ctx.connector_name.to_string(),
                None,
            );
            auth_metadata
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to build UCS auth metadata")
        }
        None => {
            let merchant_id = ctx
                .platform
                .get_processor()
                .get_account()
                .get_id()
                .get_string_repr()
                .to_string();
            Ok(
                external_services::grpc_client::unified_connector_service::ConnectorAuthMetadata {
                    connector_name: ctx.connector_name.to_string(),
                    auth_type: "NoKey".to_string(),
                    api_key: None,
                    key1: None,
                    key2: None,
                    api_secret: None,
                    auth_key_map: None,
                    merchant_id: Secret::new(merchant_id),
                    connector_config: None,
                },
            )
        }
    }
}

fn build_ucs_headers_builder(
    ctx: &WebhookGatewayContext,
    mca: Option<&domain::MerchantConnectorAccount>,
    mode: ExecutionMode,
) -> external_services::grpc_client::GrpcHeadersUcsBuilderFinal {
    let merchant_id = ctx.platform.get_processor().get_account().get_id().clone();
    let profile_id = mca
        .map(|m| m.profile_id.clone())
        .unwrap_or_else(|| consts::PROFILE_ID_UNAVAILABLE.clone());
    ctx.state
        .get_grpc_headers_ucs(mode)
        .payment_method(None)
        .payment_method_type(None)
        .lineage_ids(LineageIds::new(merchant_id, profile_id))
        .external_vault_proxy_metadata(None)
        .merchant_reference_id(None)
        .resource_id(None)
}

fn build_merchant_event_id(ctx: &WebhookGatewayContext) -> String {
    format!(
        "{}_{}_{}",
        ctx.platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
        ctx.connector_name,
        common_utils::date_time::now_unix_timestamp()
    )
}

fn event_reference_to_object_ref(
    reference: &payments_grpc::EventReference,
) -> RouterResult<Option<ObjectReferenceId>> {
    use api_models::{payments as api_payments, webhooks as api_webhooks};
    use payments_grpc::event_reference::Resource;

    let Some(resource) = reference.resource.as_ref() else {
        return Ok(None);
    };

    let out = match resource {
        Resource::Payment(payment) => {
            if let Some(merchant_txn_id) = payment.merchant_transaction_id.as_ref() {
                Some(ObjectReferenceId::PaymentId(
                    api_payments::PaymentIdType::PaymentAttemptId(merchant_txn_id.clone()),
                ))
            } else {
                payment.connector_transaction_id.as_ref().map(|ctx_id| {
                    ObjectReferenceId::PaymentId(
                        api_payments::PaymentIdType::ConnectorTransactionId(ctx_id.clone()),
                    )
                })
            }
        }
        Resource::Refund(refund) => {
            if let Some(merchant_refund_id) = refund.merchant_refund_id.as_ref() {
                Some(ObjectReferenceId::RefundId(
                    api_webhooks::RefundIdType::RefundId(merchant_refund_id.clone()),
                ))
            } else {
                refund.connector_refund_id.as_ref().map(|cr_id| {
                    ObjectReferenceId::RefundId(api_webhooks::RefundIdType::ConnectorRefundId(
                        cr_id.clone(),
                    ))
                })
            }
        }
        // The payment attempt is looked up by the payment's connector transaction id; the
        // dispute id only identifies the payment when no transaction id is given
        Resource::Dispute(dispute) => dispute
            .connector_transaction_id
            .as_ref()
            .or(dispute.connector_dispute_id.as_ref())
            .map(|id| {
                ObjectReferenceId::PaymentId(api_payments::PaymentIdType::ConnectorTransactionId(
                    id.clone(),
                ))
            }),
        Resource::Mandate(mandate) => mandate.connector_mandate_id.as_ref().map(|id| {
            ObjectReferenceId::MandateId(api_webhooks::MandateIdType::ConnectorMandateId(
                id.clone(),
            ))
        }),
        #[cfg(feature = "payouts")]
        Resource::Payout(payout) => {
            if let Some(merchant_payout_id) = payout.merchant_payout_id.as_ref() {
                Some(ObjectReferenceId::PayoutId(
                    api_webhooks::PayoutIdType::PayoutId(
                        common_utils::id_type::PayoutId::try_from(std::borrow::Cow::Owned(
                            merchant_payout_id.clone(),
                        ))
                        .change_context(errors::ApiErrorResponse::WebhookResourceNotFound)?,
                    ),
                ))
            } else {
                payout.connector_payout_id.as_ref().map(|cid| {
                    ObjectReferenceId::PayoutId(api_webhooks::PayoutIdType::ConnectorPayoutId(
                        cid.clone(),
                    ))
                })
            }
        }
        #[cfg(not(feature = "payouts"))]
        Resource::Payout(_) => None,
    };

    Ok(out)
}

async fn build_event_context(
    ctx: &WebhookGatewayContext,
    reference: &ObjectReferenceId,
) -> Option<payments_grpc::EventContext> {
    let payment_attempt = match reference {
        reference @ ObjectReferenceId::PaymentId(_) => {
            get_payment_attempt_from_object_reference_id(
                &ctx.state,
                reference.clone(),
                ctx.platform.get_processor(),
            )
            .await
            .ok()?
        }
        _ => return None,
    };

    let capture_method = payment_attempt
        .capture_method
        .and_then(|cm| payments_grpc::CaptureMethod::foreign_try_from(cm).ok())
        .map(i32::from);

    Some(payments_grpc::EventContext {
        event_context: Some(payments_grpc::event_context::EventContext::Payment(
            payments_grpc::PaymentEventContext { capture_method },
        )),
    })
}

fn ucs_ack_to_webhook_response(
    ack: payments_grpc::EventAckResponse,
) -> RouterResult<WebhookResponse<serde_json::Value>> {
    let payments_grpc::EventAckResponse {
        status_code,
        headers,
        body,
    } = ack;

    if body.is_empty() {
        return u16::try_from(status_code)
            .map(WebhookResponse::StatusCode)
            .change_context(errors::ApiErrorResponse::WebhookProcessingFailure)
            .attach_printable_lazy(|| {
                format!("Invalid status code {status_code} in UCS webhook ack")
            });
    }

    let masked_headers: Vec<(String, hyperswitch_masking::Maskable<String>)> = headers
        .into_iter()
        .map(|(k, v)| (k, hyperswitch_masking::Maskable::new_normal(v)))
        .collect();

    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) {
        return Ok(if masked_headers.is_empty() {
            WebhookResponse::Json(value)
        } else {
            WebhookResponse::JsonWithHeaders((value, masked_headers))
        });
    }

    Ok(match String::from_utf8(body.clone()) {
        Ok(text) => WebhookResponse::TextPlain(text),
        Err(_) => WebhookResponse::FileData((body, mime::APPLICATION_OCTET_STREAM)),
    })
}

#[cfg(all(test, feature = "payouts"))]
mod payout_reference_tests {
    use super::*;

    #[test]
    fn merchant_payout_reference_resolves_to_payout_id() {
        let reference = payments_grpc::EventReference {
            resource: Some(payments_grpc::event_reference::Resource::Payout(
                payments_grpc::PayoutEventReference {
                    merchant_payout_id: Some("payout_123".to_string()),
                    connector_payout_id: None,
                },
            )),
        };
        let result = event_reference_to_object_ref(&reference).expect("payout reference");
        assert!(matches!(result, Some(ObjectReferenceId::PayoutId(
            api_models::webhooks::PayoutIdType::PayoutId(id)
        )) if id.get_string_repr() == "payout_123"));
    }
}
