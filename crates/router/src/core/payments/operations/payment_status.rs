use std::marker::PhantomData;

use api_models::enums::FrmSuggestion;
use async_trait::async_trait;
use common_utils::ext_traits::AsyncExt;
use error_stack::ResultExt;
use hyperswitch_domain_models::mandates::{self, MandateTransactionType};
use router_derive::PaymentOperation;
use router_env::{instrument, logger};

use super::{BoxedOperation, Domain, GetTracker, Operation, UpdateTracker, ValidateRequest};
use crate::{
    core::{
        configs::dimension_state,
        errors::{self, CustomResult, RouterResult, StorageErrorExt},
        payment_methods::transformers as pm_transformers,
        payments::{
            helpers, operations, types as payment_types, CustomerDetails, PaymentAddress,
            PaymentData,
        },
        utils as core_utils,
    },
    events::audit_events::{AuditEvent, AuditEventType},
    routes::{app::ReqState, SessionState},
    services,
    types::{
        api, domain,
        storage::{self, enums},
        transformers::ForeignFrom,
    },
    utils::OptionExt,
};

#[derive(Debug, Clone, Copy, PaymentOperation)]
#[operation(operations = "all", flow = "sync")]
pub struct PaymentStatus;

type PaymentStatusOperation<'b, F, R> = BoxedOperation<'b, F, R, PaymentData<F>>;

impl<F: Send + Clone + Sync> Operation<F, api::PaymentsRequest> for PaymentStatus {
    type Data = PaymentData<F>;
    fn to_domain(&self) -> RouterResult<&dyn Domain<F, api::PaymentsRequest, PaymentData<F>>> {
        Ok(self)
    }
    fn to_update_tracker(
        &self,
    ) -> RouterResult<&(dyn UpdateTracker<F, PaymentData<F>, api::PaymentsRequest> + Send + Sync)>
    {
        Ok(self)
    }
}
impl<F: Send + Clone + Sync> Operation<F, api::PaymentsRequest> for &PaymentStatus {
    type Data = PaymentData<F>;
    fn to_domain(&self) -> RouterResult<&dyn Domain<F, api::PaymentsRequest, PaymentData<F>>> {
        Ok(*self)
    }
    fn to_update_tracker(
        &self,
    ) -> RouterResult<&(dyn UpdateTracker<F, PaymentData<F>, api::PaymentsRequest> + Send + Sync)>
    {
        Ok(*self)
    }
}

#[async_trait]
impl<F: Clone + Send + Sync> Domain<F, api::PaymentsRequest, PaymentData<F>> for PaymentStatus {
    #[instrument(skip_all)]
    async fn get_or_create_customer_details<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        request: Option<CustomerDetails>,
        provider: &domain::Provider,
        initiator: Option<&domain::Initiator>,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
        _mandate_type: Option<MandateTransactionType>,
    ) -> CustomResult<
        (
            PaymentStatusOperation<'a, F, api::PaymentsRequest>,
            Option<domain::Customer>,
        ),
        errors::StorageError,
    > {
        match provider.get_account().merchant_account_type {
            common_enums::MerchantAccountType::Standard => {
                helpers::create_customer_if_not_exist(
                    state,
                    Box::new(self),
                    payment_data,
                    request,
                    provider,
                    initiator,
                    dimensions,
                )
                .await
            }
            common_enums::MerchantAccountType::Platform => {
                let customer = helpers::get_customer_if_exists(
                    state,
                    request.as_ref().and_then(|r| r.customer_id.as_ref()),
                    payment_data.payment_intent.customer_id.as_ref(),
                    provider,
                )
                .await?;

                Ok((Box::new(self), customer))
            }
            common_enums::MerchantAccountType::Connected => {
                Err(errors::StorageError::ValueNotFound(
                    "Connected merchant cannot be a provider".to_string(),
                )
                .into())
            }
        }
    }

    #[instrument(skip_all)]
    async fn make_pm_data<'a>(
        &'a self,
        _state: &'a SessionState,
        _payment_data: &mut PaymentData<F>,
        _storage_scheme: enums::MerchantStorageScheme,
        _platform: &domain::Platform,
        _business_profile: &domain::Profile,
        _should_retry_with_pan: bool,
    ) -> RouterResult<(
        PaymentStatusOperation<'a, F, api::PaymentsRequest>,
        Option<domain::PaymentMethodData>,
        Option<String>,
    )> {
        Ok((Box::new(self), None, None))
    }

    #[instrument(skip_all)]
    async fn add_task_to_process_tracker<'a>(
        &'a self,
        state: &'a SessionState,
        payment_attempt: &storage::PaymentAttempt,
        requeue: bool,
        schedule_time: Option<time::PrimitiveDateTime>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        helpers::add_domain_task_to_pt(self, state, payment_attempt, requeue, schedule_time).await
    }

    async fn get_connector<'a>(
        &'a self,
        _processor: &domain::Processor,
        state: &SessionState,
        request: &api::PaymentsRequest,
        _payment_intent: &storage::PaymentIntent,
    ) -> CustomResult<api::ConnectorChoice, errors::ApiErrorResponse> {
        helpers::get_connector_default(state, request.routing.clone()).await
    }

    #[instrument(skip_all)]
    async fn guard_payment_against_blocklist<'a>(
        &'a self,
        _state: &SessionState,
        _processor: &domain::Processor,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        _payment_data: &mut PaymentData<F>,
        _business_profile: &domain::Profile,
    ) -> CustomResult<bool, errors::ApiErrorResponse> {
        Ok(false)
    }
}

#[async_trait]
impl<F: Clone + Sync> UpdateTracker<F, PaymentData<F>, api::PaymentsRequest> for PaymentStatus {
    async fn update_trackers<'b>(
        &'b self,
        _state: &'b SessionState,
        req_state: ReqState,
        _processor: &domain::Processor,
        payment_data: PaymentData<F>,
        _frm_suggestion: Option<FrmSuggestion>,
        _header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<(
        PaymentStatusOperation<'b, F, api::PaymentsRequest>,
        PaymentData<F>,
    )>
    where
        F: 'b + Send,
    {
        req_state
            .event_context
            .event(AuditEvent::new(AuditEventType::PaymentStatus))
            .with(payment_data.to_event())
            .emit();

        Ok((Box::new(self), payment_data))
    }
}

#[async_trait]
impl<F: Clone + Sync> UpdateTracker<F, PaymentData<F>, api::PaymentsRetrieveRequest>
    for PaymentStatus
{
    async fn update_trackers<'b>(
        &'b self,
        _state: &'b SessionState,
        req_state: ReqState,
        _processor: &domain::Processor,
        payment_data: PaymentData<F>,
        _frm_suggestion: Option<FrmSuggestion>,
        _header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<(
        PaymentStatusOperation<'b, F, api::PaymentsRetrieveRequest>,
        PaymentData<F>,
    )>
    where
        F: 'b + Send,
    {
        req_state
            .event_context
            .event(AuditEvent::new(AuditEventType::PaymentStatus))
            .with(payment_data.to_event())
            .emit();

        Ok((Box::new(self), payment_data))
    }
}

#[async_trait]
impl<F: Send + Clone + Sync> GetTracker<F, PaymentData<F>, api::PaymentsRetrieveRequest>
    for PaymentStatus
{
    #[instrument(skip_all)]
    async fn get_trackers<'a>(
        &'a self,
        state: &'a SessionState,
        payment_id: &api::PaymentIdType,
        request: &api::PaymentsRetrieveRequest,
        platform: &domain::Platform,
        _auth_flow: services::AuthFlow,
        _flow_kind: operations::PaymentFlowKind,
        _header_payload: &hyperswitch_domain_models::payments::HeaderPayload,
        _payment_method_fetch_data: operations::PaymentMethodFetchData,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
        profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
    ) -> RouterResult<
        operations::GetTrackerResponse<'a, F, api::PaymentsRetrieveRequest, PaymentData<F>>,
    > {
        Box::pin(get_tracker_for_sync(
            payment_id,
            &platform.clone(),
            state,
            request,
            self,
            platform.get_processor().get_storage_scheme(),
            dimensions,
            payment_pre_fetched_info,
            profile_id_from_auth_layer,
        ))
        .await
    }
}

#[cfg(feature = "v2")]
async fn get_tracker_for_sync<
    'a,
    F: Send + Clone,
    Op: Operation<F, api::PaymentsRetrieveRequest, Data = PaymentData<F>> + 'a + Send + Sync,
>(
    _payment_id: &api::PaymentIdType,
    _platform: &domain::Platform,
    _state: &SessionState,
    _request: &api::PaymentsRetrieveRequest,
    _operation: Op,
    _storage_scheme: enums::MerchantStorageScheme,
    _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    _payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
) -> RouterResult<operations::GetTrackerResponse<'a, F, api::PaymentsRetrieveRequest, PaymentData<F>>>
{
    todo!()
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
async fn get_tracker_for_sync<
    'a,
    F: Send + Clone,
    Op: Operation<F, api::PaymentsRetrieveRequest, Data = PaymentData<F>> + 'a + Send + Sync,
>(
    payment_id: &api::PaymentIdType,
    platform: &domain::Platform,
    state: &SessionState,
    request: &api::PaymentsRetrieveRequest,
    operation: Op,
    storage_scheme: domain::ProcessorStorageScheme,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
    profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
) -> RouterResult<operations::GetTrackerResponse<'a, F, api::PaymentsRetrieveRequest, PaymentData<F>>>
{
    let (payment_intent, mut payment_attempt, currency, amount);

    (payment_intent, payment_attempt) = match payment_pre_fetched_info {
        Some(pre_fetched_info) => {
            helpers::validate_payment_profile(
                profile_id_from_auth_layer,
                pre_fetched_info.payment_intent.profile_id.as_ref(),
            )?;
            (
                pre_fetched_info.payment_intent,
                pre_fetched_info.payment_attempt,
            )
        }
        None => {
            get_payment_intent_payment_attempt(
                state,
                payment_id,
                &platform.get_processor().get_processor_merchant_id(),
                platform.get_processor().get_key_store(),
                storage_scheme,
                profile_id_from_auth_layer,
            )
            .await?
        }
    };

    helpers::authenticate_client_secret(request.client_secret.as_ref(), &payment_intent)?;

    let payment_id = payment_attempt.payment_id.clone();

    currency = payment_attempt.currency.get_required_value("currency")?;
    amount = payment_attempt.get_total_amount().into();

    let shipping_address = helpers::get_address_by_id(
        state,
        payment_intent.shipping_address_id.clone(),
        platform.get_processor().get_key_store(),
        &payment_intent.payment_id.clone(),
        platform.get_processor().get_account().get_id(),
        platform.get_processor().get_account().storage_scheme,
    )
    .await?;
    let billing_address = helpers::get_address_by_id(
        state,
        payment_intent.billing_address_id.clone(),
        platform.get_processor().get_key_store(),
        &payment_intent.payment_id.clone(),
        platform.get_processor().get_account().get_id(),
        platform.get_processor().get_account().storage_scheme,
    )
    .await?;

    let payment_method_billing = helpers::get_address_by_id(
        state,
        payment_attempt.payment_method_billing_address_id.clone(),
        platform.get_processor().get_key_store(),
        &payment_intent.payment_id.clone(),
        platform.get_processor().get_account().get_id(),
        platform.get_processor().get_account().storage_scheme,
    )
    .await?;

    payment_attempt.encoded_data.clone_from(&request.param);
    let db = &*state.store;
    let attempts = match request.expand_attempts {
        Some(true) => {
            Some(db
                .find_attempts_by_processor_merchant_id_payment_id(&platform.get_processor().get_processor_merchant_id(), &payment_id, storage_scheme, platform.get_processor().get_key_store())
                .await
                .change_context(errors::ApiErrorResponse::PaymentNotFound)
                .attach_printable_lazy(|| {
                    format!("Error while retrieving attempt list for, merchant_id: {:?}, payment_id: {payment_id:?}",platform.get_processor().get_account().get_id())
                })?)
        },
        _ => None,
    };

    let multiple_capture_data = if payment_attempt.multiple_capture_count > Some(0) {
        let captures = db
            .find_all_captures_by_merchant_id_payment_id_authorized_attempt_id(
                &payment_attempt.merchant_id,
                &payment_attempt.payment_id,
                &payment_attempt.attempt_id,
                storage_scheme.inner(),
            )
            .await
            .change_context(errors::ApiErrorResponse::PaymentNotFound)
                .attach_printable_lazy(|| {
                    format!("Error while retrieving capture list for, merchant_id: {:?}, payment_id: {payment_id:?}", platform.get_processor().get_account().get_id())
                })?;
        Some(payment_types::MultipleCaptureData::new_for_sync(
            captures,
            request.expand_captures,
        )?)
    } else {
        None
    };

    let refunds = db
        .find_refund_by_payment_id_processor_merchant_id(
            &payment_id,
            platform.get_processor().get_account().get_id(),
            storage_scheme.inner(),
        )
        .await
        .change_context(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable_lazy(|| {
            format!(
                "Failed while getting refund list for, payment_id: {:?}, merchant_id: {:?}",
                payment_id,
                platform.get_processor().get_account().get_id()
            )
        })?;

    let authorizations = db
        .find_all_authorizations_by_processor_merchant_id_payment_id(
            platform.get_processor().get_account().get_id(),
            &payment_id,
        )
        .await
        .change_context(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable_lazy(|| {
            format!(
                "Failed while getting authorizations list for, payment_id: {:?}, merchant_id: {:?}",
                payment_id,
                platform.get_processor().get_account().get_id()
            )
        })?;

    let disputes = db
        .find_disputes_by_processor_merchant_id_payment_id(
            platform.get_processor().get_account().get_id(),
            &payment_id,
            platform.get_processor().get_account().storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::PaymentNotFound)
        .attach_printable_lazy(|| {
            format!("Error while retrieving dispute list for, merchant_id: {:?}, payment_id: {payment_id:?}", platform.get_processor().get_account().get_id())
        })?;

    #[cfg(feature = "frm")]
    let frm_response = match payment_attempt.active_frm_id.clone() {
        Some(frm_id) => db
            .find_fraud_check_by_frm_id(frm_id)
            .await
            .to_not_found_response(errors::ApiErrorResponse::FraudCheckNotFound)
            .attach_printable_lazy(|| {
                format!("Error while retrieving frm_response, merchant_id: {:?}, payment_id: {payment_id:?}", platform.get_processor().get_account().get_id())
            })
            .inspect_err(|error| {
                logger::error!(?error, "Failed to fetch fraud check record")
            })
            .ok(),
        None => None,
    };
    #[cfg(not(feature = "frm"))]
    let frm_response = None;

    let contains_encoded_data = payment_attempt.encoded_data.is_some();

    let creds_identifier = request
        .merchant_connector_details
        .as_ref()
        .map(|mcd| mcd.creds_identifier.to_owned());
    request
        .merchant_connector_details
        .to_owned()
        .async_map(|mcd| async {
            helpers::insert_merchant_connector_creds_to_config(db, platform.get_processor(), mcd)
                .await
        })
        .await
        .transpose()?;

    let profile_id = payment_intent
        .profile_id
        .clone()
        .get_required_value("profile_id")
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("'profile_id' not set in payment intent")?;

    let business_profile = state
        .accounts_store
        .find_business_profile_by_profile_id(platform.get_processor().get_key_store(), &profile_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: profile_id.get_string_repr().to_owned(),
        })?;

    let payment_method_info =
        if let Some(ref payment_method_id) = payment_attempt.payment_method_id.clone() {
            let feature_config = core_utils::get_feature_config(state, platform, dimensions).await;
            let payment_method_info = match db
                .find_payment_method(
                    platform.get_provider().get_key_store(),
                    payment_method_id,
                    storage_scheme.inner(),
                )
                .await
            {
                Ok(pm) => Some(pm),
                Err(error) if error.current_context().is_db_not_found() => None,
                Err(error) => Err(error)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Error retrieving payment method from db")?,
            };
            let use_modular = payment_method_info.as_ref().map_or(
                feature_config.is_payment_method_modular_allowed,
                |pm| {
                    feature_config.should_use_modular_pm_path(
                        Some(pm.version),
                        pm.compatibility_updated_at,
                        Some(pm.last_modified),
                    )
                },
            );

            if use_modular {
                match Box::pin(pm_transformers::fetch_payment_method_from_modular_service(
                    state,
                    platform,
                    &profile_id,
                    payment_method_id,
                    None,
                    false,
                    false,
                ))
                .await
                {
                    Ok(pm) => Some(pm.payment_method),
                    Err(error) => {
                        // Historical payments remain readable after PM deletion or an outage.
                        logger::warn!(
                            ?error,
                            "Modular PM metadata unavailable during payment sync"
                        );
                        None
                    }
                }
            } else {
                payment_method_info
            }
        } else {
            None
        };

    let key_manager_state = &(state).into();

    // When the authentication micro-service is enabled, the authentication record lives in that
    // service and is never stored locally, so there is nothing to fetch here.
    let authentication_id = payment_attempt
        .authentication_id
        .as_ref()
        .filter(|_| state.conf.micro_services.authentication_service.is_none());

    let authentication_store = if let Some(authentication_id) = authentication_id {
        let authentication = db
            .find_authentication_by_processor_merchant_id_authentication_id(
                platform.get_processor().get_account().get_id(),
                authentication_id,
                platform.get_processor().get_key_store(),
                key_manager_state,
                platform.get_processor().get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::InternalServerError)
            .attach_printable_lazy(|| {
                format!(
                    "Error while fetching authentication record with authentication_id {}",
                    authentication_id.get_string_repr()
                )
            })?;

        Some(
            hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore {
                authentication,
                cavv: None, // marking this as None since we don't need authentication value in payment status flow
            },
        )
    } else {
        None
    };

    let payment_link_data = payment_intent
        .payment_link_id
        .as_ref()
        .async_map(|id| crate::core::payments::get_payment_link_response_from_id(state, id))
        .await
        .transpose()?;

    let mandate_id = payment_attempt
        .mandate_id
        .clone()
        .map(|id| mandates::MandateIds {
            mandate_id: Some(id),
            mandate_reference_id: None,
        })
        .or_else(|| {
            // Some CIT setup flows only have the connector mandate reference at this point.
            // Preserve it so status responses can still carry mandate details before an
            // internal mandate_id is available.
            payment_attempt
                .connector_mandate_detail
                .clone()
                .map(|connector_mandate_detail| mandates::MandateIds {
                    mandate_id: None,
                    mandate_reference_id: Some(mandates::MandateReferenceId::ConnectorMandateId(
                        mandates::ConnectorMandateReferenceId::foreign_from(
                            connector_mandate_detail,
                        ),
                    )),
                })
        });

    let payment_data = PaymentData {
        capture_feature_metadata: None,
        flow: PhantomData,
        previous_db_records: (payment_attempt.clone(), payment_intent.clone()),
        payment_intent,
        currency,
        amount,
        mandate_id,
        mandate_connector: None,
        setup_mandate: None,
        customer_acceptance: None,
        token: None,
        address: PaymentAddress::new(
            shipping_address.as_ref().map(From::from),
            billing_address.as_ref().map(From::from),
            payment_method_billing.as_ref().map(From::from),
            business_profile.use_billing_as_payment_method_billing,
        ),
        token_data: None,
        confirm: Some(request.force_sync),
        payment_method_data: None,
        payment_method_token: None,
        payment_method_info,
        force_sync: Some(
            request.force_sync
                && (helpers::check_force_psync_precondition(payment_attempt.status)
                    || contains_encoded_data),
        ),
        all_keys_required: request.all_keys_required,
        payment_attempt,
        refunds,
        disputes,
        attempts,
        sessions_token: vec![],
        card_cvc: None,
        creds_identifier,
        pm_token: None,
        connector_customer_id: None,
        recurring_mandate_payment_data: None,
        multiple_capture_data,
        redirect_response: None,
        payment_link_data,
        surcharge_details: None,
        frm_message: frm_response,
        incremental_authorization_details: None,
        authorizations,
        authentication: authentication_store,
        recurring_details: None,
        poll_config: None,
        tax_data: None,
        session_id: None,
        service_details: None,
        card_testing_guard_data: None,
        vault_operation: None,
        threeds_method_comp_ind: None,
        whole_connector_response: None,
        is_manual_retry_enabled: business_profile.is_manual_retry_enabled,
        is_l2_l3_enabled: business_profile.is_l2_l3_enabled,
        external_authentication_data: None,
        client_session_id: None,
        vault_session_details: None,
        external_vault_pmd: None,
        update_request_fields: None,
    };

    let get_trackers_response = operations::GetTrackerResponse {
        operation: Box::new(operation),
        customer_details: None,
        payment_data,
        business_profile,
        mandate_type: None,
    };

    Ok(get_trackers_response)
}

impl<F: Send + Clone + Sync> ValidateRequest<F, api::PaymentsRetrieveRequest, PaymentData<F>>
    for PaymentStatus
{
    fn validate_request<'b>(
        &'b self,
        request: &api::PaymentsRetrieveRequest,
        processor: &domain::Processor,
    ) -> RouterResult<(
        PaymentStatusOperation<'b, F, api::PaymentsRetrieveRequest>,
        operations::ValidateResult,
    )> {
        let request_merchant_id = request.merchant_id.as_ref();
        helpers::validate_merchant_id(processor.get_account().get_id(), request_merchant_id)
            .change_context(errors::ApiErrorResponse::InvalidDataFormat {
                field_name: "merchant_id".into(),
                expected_format: "merchant_id from merchant account".to_string(),
            })?;

        Ok((
            Box::new(self),
            operations::ValidateResult {
                merchant_id: processor.get_account().get_id().to_owned(),
                payment_id: request.resource_id.clone(),
                storage_scheme: processor.get_account().storage_scheme,
                requeue: false,
            },
        ))
    }
}

pub async fn get_payment_intent_payment_attempt(
    state: &SessionState,
    payment_id: &api::PaymentIdType,
    processor_merchant_id: &domain::ProcessorMerchantId,
    key_store: &domain::ProcessorKeyStore,
    storage_scheme: domain::ProcessorStorageScheme,
    profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
) -> RouterResult<(storage::PaymentIntent, storage::PaymentAttempt)> {
    let db = &*state.store;
    let get_pi_pa = || async {
        let (pi, pa);
        match payment_id {
            api_models::payments::PaymentIdType::PaymentIntentId(ref id) => {
                pi = helpers::find_payment_intent(
                    db,
                    id,
                    processor_merchant_id,
                    key_store,
                    storage_scheme,
                    profile_id_from_auth_layer,
                )
                .await?;
                pa = db
                    .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                        &pi.payment_id,
                        processor_merchant_id,
                        pi.active_attempt.get_id().as_str(),
                        storage_scheme,
                        key_store,
                    )
                    .await?;
            }
            api_models::payments::PaymentIdType::ConnectorTransactionId(ref id) => {
                let referenced_attempt = db
                    .find_payment_attempt_by_processor_merchant_id_connector_txn_id(
                        processor_merchant_id,
                        id,
                        storage_scheme,
                        key_store,
                    )
                    .await?;
                pi = helpers::find_payment_intent(
                    db,
                    &referenced_attempt.payment_id,
                    processor_merchant_id,
                    key_store,
                    storage_scheme,
                    profile_id_from_auth_layer,
                )
                .await?;
                // The reverse lookup can still point to the original attempt for shared TXIDs.
                // Resolve to the active attempt only when it belongs to the same collection.
                pa = if helpers::is_santander_pix_mit_collection(&pi, &referenced_attempt)
                    && referenced_attempt.attempt_id != pi.active_attempt.get_id()
                {
                    let active = db
                        .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                            &pi.payment_id,
                            processor_merchant_id,
                            &pi.active_attempt.get_id(),
                            storage_scheme,
                            key_store,
                        )
                        .await?;
                    if active.merchant_connector_id == referenced_attempt.merchant_connector_id
                        && active.connector == referenced_attempt.connector
                        && active.get_connector_payment_id() == Some(id.as_str())
                    {
                        active
                    } else {
                        referenced_attempt
                    }
                } else {
                    referenced_attempt
                };
            }
            api_models::payments::PaymentIdType::PaymentAttemptId(ref id) => {
                pa = db
                    .find_payment_attempt_by_attempt_id_processor_merchant_id(
                        id,
                        processor_merchant_id,
                        storage_scheme,
                        key_store,
                    )
                    .await?;
                pi = helpers::find_payment_intent(
                    db,
                    &pa.payment_id,
                    processor_merchant_id,
                    key_store,
                    storage_scheme,
                    profile_id_from_auth_layer,
                )
                .await?;
            }
        }
        error_stack::Result::<_, errors::StorageError>::Ok((pi, pa))
    };

    get_pi_pa()
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)

    // TODO (#7195): Add platform merchant account validation once client_secret auth is solved
}
