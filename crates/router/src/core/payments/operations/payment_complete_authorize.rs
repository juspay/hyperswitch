use std::marker::PhantomData;

use api_models::enums::FrmSuggestion;
use async_trait::async_trait;
use common_utils::ext_traits::{AsyncExt, ValueExt};
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::mandates;
use router_derive::PaymentOperation;
use router_env::instrument;

use super::{BoxedOperation, Domain, GetTracker, Operation, UpdateTracker, ValidateRequest};
use crate::{
    core::{
        configs::dimension_state,
        errors::{self, CustomResult, RouterResult, StorageErrorExt},
        mandate::helpers as m_helpers,
        payment_methods::transformers as pm_transformers,
        payments::{
            self, helpers, operations, CustomerDetails, OperationSessionGetters, PaymentAddress,
            PaymentData,
        },
        utils as core_utils,
    },
    events::audit_events::{AuditEvent, AuditEventType},
    routes::{app::ReqState, SessionState},
    services,
    types::{
        api::{self, CustomerAcceptance, PaymentIdTypeExt},
        domain,
        storage::{self, enums as storage_enums},
    },
    utils::{self, OptionExt},
};

#[derive(Debug, Clone, Copy, PaymentOperation)]
#[operation(operations = "all", flow = "authorize")]
pub struct CompleteAuthorize;

type CompleteAuthorizeOperation<'b, F> =
    BoxedOperation<'b, F, api::PaymentsRequest, PaymentData<F>>;

// Modular session tokens can lack a legacy locker entry. Use the locker data when
// present, and otherwise verify the token against the attempt before continuing.
async fn complete_authorize_token_data(
    legacy: RouterResult<storage::PaymentTokenData>,
    allow_modular_lookup: bool,
    verify_modular_token: impl std::future::Future<Output = RouterResult<bool>>,
) -> RouterResult<Option<storage::PaymentTokenData>> {
    match legacy {
        Ok(data) => Ok(Some(data)),
        Err(missing)
            if allow_modular_lookup
                && matches!(
                    missing.current_context(),
                    errors::ApiErrorResponse::UnprocessableEntity { .. }
                ) =>
        {
            match verify_modular_token.await {
                Ok(true) => Ok(None),
                Ok(false) => Err(missing),
                Err(err) => Err(missing.attach_printable(err)),
            }
        }
        Err(err) => Err(err),
    }
}

#[async_trait]
impl<F: Send + Clone + Sync> GetTracker<F, PaymentData<F>, api::PaymentsRequest>
    for CompleteAuthorize
{
    #[instrument(skip_all)]
    async fn get_trackers<'a>(
        &'a self,
        state: &'a SessionState,
        payment_id: &api::PaymentIdType,
        request: &api::PaymentsRequest,
        platform: &domain::Platform,
        _auth_flow: services::AuthFlow,
        _flow_kind: operations::PaymentFlowKind,
        _header_payload: &hyperswitch_domain_models::payments::HeaderPayload,
        payment_method_fetch_data: operations::PaymentMethodFetchData,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
        profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
    ) -> RouterResult<operations::GetTrackerResponse<'a, F, api::PaymentsRequest, PaymentData<F>>>
    {
        let operations::PaymentMethodFetchData {
            payment_intent: prefetched_payment_intent,
            payment_method_info: prefetched_payment_method_info,
            ..
        } = payment_method_fetch_data;
        let (pre_fetched_intent, pre_fetched_attempt) = match payment_pre_fetched_info {
            Some(info) => (Some(info.payment_intent), Some(info.payment_attempt)),
            None => (None, None),
        };
        let db = &*state.store;

        let processor_merchant_id = platform.get_processor().get_processor_merchant_id();
        let storage_scheme = platform.get_processor().get_storage_scheme();
        let (mut payment_intent, mut payment_attempt, currency, amount);

        let payment_id = payment_id
            .get_payment_intent_id()
            .change_context(errors::ApiErrorResponse::PaymentNotFound)?;

        payment_intent = match pre_fetched_intent.or(prefetched_payment_intent) {
            Some(payment_intent) => {
                helpers::validate_payment_profile(
                    profile_id_from_auth_layer,
                    payment_intent.profile_id.as_ref(),
                )?;
                payment_intent
            }
            None => helpers::find_payment_intent(
                db,
                &payment_id,
                &processor_merchant_id,
                platform.get_processor().get_key_store(),
                storage_scheme,
                profile_id_from_auth_layer,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };

        // TODO (#7195): Add platform merchant account validation once client_secret auth is solved

        payment_intent.setup_future_usage = request
            .setup_future_usage
            .or(payment_intent.setup_future_usage);

        helpers::authenticate_client_secret(request.client_secret.as_ref(), &payment_intent)?;

        helpers::validate_payment_status_against_not_allowed_statuses(
            payment_intent.status,
            &[
                storage_enums::IntentStatus::Failed,
                storage_enums::IntentStatus::Succeeded,
                storage_enums::IntentStatus::Review,
            ],
            "confirm",
        )?;

        let browser_info = request
            .browser_info
            .clone()
            .as_ref()
            .map(utils::Encode::encode_to_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "browser_info".into(),
            })?;

        let recurring_details = request.recurring_details.clone();

        payment_attempt = match pre_fetched_attempt {
            Some(attempt) => attempt,
            None => db
                .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                    &payment_intent.payment_id,
                    &processor_merchant_id,
                    &payment_intent.active_attempt.get_id(),
                    storage_scheme,
                    platform.get_processor().get_key_store(),
                )
                .await
                .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };

        let mandate_type = m_helpers::get_mandate_type(
            request.mandate_data.clone(),
            request.off_session,
            payment_intent.setup_future_usage,
            request.customer_acceptance.clone(),
            request.payment_token.clone(),
            payment_attempt.payment_method,
        )
        .change_context(errors::ApiErrorResponse::MandateValidationFailed {
            reason: "Expected one out of recurring_details and mandate_data but got both".into(),
        })?;
        let m_helpers::MandateGenericData {
            token,
            payment_method,
            payment_method_type,
            mandate_data,
            recurring_mandate_payment_data,
            mandate_connector,
            payment_method_info,
            fetched_mandate: _,
        } = Box::pin(helpers::get_token_pm_type_mandate_details(
            state,
            request,
            mandate_type.to_owned(),
            platform,
            payment_attempt.payment_method_id.clone(),
            payment_intent.customer_id.as_ref(),
            prefetched_payment_method_info.clone(),
        ))
        .await?;

        let payment_method_info = payment_method_info.or(prefetched_payment_method_info);

        // Priority: request > payment_attempt > payment_method_info
        let customer_acceptance: Option<CustomerAcceptance> =
            if let Some(ca) = request.customer_acceptance.clone() {
                Some(ca)
            } else if let Some(ca) = payment_attempt.customer_acceptance.clone() {
                Some(
                    ca.parse_value::<CustomerAcceptance>("CustomerAcceptance")
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable(
                            "Failed to deserialize customer_acceptance from payment_attempt",
                        )?,
                )
            } else if let Some(ca) = payment_method_info
                .as_ref()
                .and_then(|pm| pm.customer_acceptance.clone())
            {
                Some(
                    ca.parse_value::<CustomerAcceptance>("CustomerAcceptance")
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable(
                            "Failed to deserialize customer_acceptance from payment_method_info",
                        )?,
                )
            } else {
                None
            };
        let token = token.or_else(|| payment_attempt.payment_token.clone());

        if let Some(payment_method) = payment_method {
            let should_validate_pm_or_token_given =
                //this validation should happen if data was stored in the vault
                helpers::should_store_payment_method_data_in_vault(
                    &state.conf.temp_locker_enable_config,
                    payment_attempt.connector.clone(),
                    payment_method,
                );
            if should_validate_pm_or_token_given {
                helpers::validate_pm_or_token_given(
                    request.payment_method,
                    &request
                        .payment_method_data
                        .as_ref()
                        .and_then(|pmd| pmd.payment_method_data.clone()),
                    request.payment_method_type,
                    mandate_type,
                    &token,
                    &request.ctp_service_details,
                )?;
            }
        }

        let token_data = if let Some((token, payment_method)) = token
            .as_ref()
            .zip(payment_method.or(payment_attempt.payment_method))
        {
            let legacy =
                helpers::retrieve_payment_token_data(state, token.clone(), Some(payment_method))
                    .await;
            let allow_modular_lookup = legacy.is_err()
                && payment_attempt.payment_token.as_ref() == Some(token)
                && payment_method_info
                    .as_ref()
                    .is_some_and(|pm| pm.version == common_enums::ApiVersion::V2)
                && core_utils::get_feature_config(state, platform, dimensions)
                    .await
                    .is_payment_method_modular_allowed;
            complete_authorize_token_data(legacy, allow_modular_lookup, async {
                let profile_id = payment_intent
                    .profile_id
                    .as_ref()
                    .get_required_value("profile_id")?;
                let resolved =
                    Box::pin(pm_transformers::fetch_payment_method_from_modular_service(
                        state, platform, profile_id, token, None, false, false,
                    ))
                    .await?
                    .payment_method;
                Ok(
                    Some(resolved.get_id()) == payment_attempt.payment_method_id.as_ref()
                        && resolved.payment_method == Some(payment_method),
                )
            })
            .await?
        } else {
            None
        };

        payment_attempt.payment_method = payment_method.or(payment_attempt.payment_method);
        payment_attempt.browser_info = browser_info.or(payment_attempt.browser_info);
        payment_attempt.payment_method_type =
            payment_method_type.or(payment_attempt.payment_method_type);
        payment_attempt.payment_experience = request
            .payment_experience
            .or(payment_attempt.payment_experience);
        currency = payment_attempt.currency.get_required_value("currency")?;
        amount = payment_attempt.get_total_amount().into();

        let customer_id = payment_intent
            .customer_id
            .as_ref()
            .or(request.customer_id.as_ref())
            .cloned();

        helpers::validate_customer_id_mandatory_cases(
            request.setup_future_usage.is_some(),
            customer_id.as_ref(),
        )?;

        let shipping_address = helpers::create_or_update_address_for_payment_by_request(
            state,
            request.shipping.as_ref(),
            payment_intent.shipping_address_id.clone().as_deref(),
            &processor_merchant_id,
            payment_intent.customer_id.as_ref(),
            platform.get_processor().get_key_store(),
            &payment_id,
            storage_scheme.inner(),
        )
        .await?;

        payment_intent.shipping_address_id = shipping_address
            .as_ref()
            .map(|shipping_address| shipping_address.address_id.clone());

        let billing_address = helpers::get_address_by_id(
            state,
            payment_intent.billing_address_id.clone(),
            platform.get_processor().get_key_store(),
            &payment_intent.payment_id,
            &processor_merchant_id,
            platform.get_processor().get_account().storage_scheme,
        )
        .await?;

        let payment_method_billing = helpers::get_address_by_id(
            state,
            payment_attempt.payment_method_billing_address_id.clone(),
            platform.get_processor().get_key_store(),
            &payment_intent.payment_id,
            &processor_merchant_id,
            platform.get_processor().get_account().storage_scheme,
        )
        .await?;

        let redirect_response = request
            .feature_metadata
            .as_ref()
            .and_then(|fm| fm.redirect_response.clone());

        payment_intent.shipping_address_id = shipping_address.clone().map(|i| i.address_id);
        payment_intent.billing_address_id = billing_address.clone().map(|i| i.address_id);
        payment_intent.return_url = request
            .return_url
            .as_ref()
            .map(|a| a.to_string())
            .or(payment_intent.return_url);

        payment_intent.allowed_payment_method_types = request
            .get_allowed_payment_method_types_as_value()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error converting allowed_payment_types to Value")?
            .or(payment_intent.allowed_payment_method_types);

        payment_intent.connector_metadata = request
            .get_connector_metadata_as_value()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error converting connector_metadata to Value")?
            .or(payment_intent.connector_metadata);

        let stored_feature_metadata = payment_intent
            .get_optional_feature_metadata()
            .change_context(errors::ApiErrorResponse::InternalServerError)?;
        let feature_metadata = match request.feature_metadata.clone() {
            Some(metadata) => Some(metadata.merge(stored_feature_metadata)),
            None => stored_feature_metadata,
        };
        payment_intent.feature_metadata = feature_metadata
            .map(serde_json::to_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)?
            .map(hyperswitch_masking::Secret::new);

        payment_intent.metadata = request.metadata.clone().or(payment_intent.metadata);

        // The operation merges mandate data from both request and payment_attempt
        let setup_mandate = mandate_data;

        let mandate_details_present =
            payment_attempt.mandate_details.is_some() || request.mandate_data.is_some();
        helpers::validate_mandate_data_and_future_usage(
            payment_intent.setup_future_usage,
            mandate_details_present,
        )?;
        let profile_id = payment_intent
            .profile_id
            .as_ref()
            .get_required_value("profile_id")
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("'profile_id' not set in payment intent")?;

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

        let creds_identifier =
            request
                .merchant_connector_details
                .as_ref()
                .map(|merchant_connector_details| {
                    merchant_connector_details.creds_identifier.to_owned()
                });

        let customer_document_details = payment_intent
            .get_customer_document_details()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "failed while fetching customer_document_details from payment_intent",
            )?;

        let payment_data = PaymentData {
            capture_feature_metadata: None,
            flow: PhantomData,
            previous_db_records: (payment_attempt.clone(), payment_intent.clone()),
            payment_intent,
            payment_attempt,
            currency,
            amount,
            mandate_id: None,
            mandate_connector,
            setup_mandate,
            customer_acceptance,
            token,
            token_data,
            address: PaymentAddress::new(
                shipping_address.as_ref().map(From::from),
                billing_address.as_ref().map(From::from),
                payment_method_billing.as_ref().map(From::from),
                business_profile.use_billing_as_payment_method_billing,
            ),
            confirm: request.confirm,
            payment_method_data: request
                .payment_method_data
                .as_ref()
                .and_then(|pmd| pmd.payment_method_data.clone().map(Into::into)),
            payment_method_token: None,
            payment_method_info,
            force_sync: None,
            all_keys_required: None,
            refunds: vec![],
            disputes: vec![],
            attempts: None,
            sessions_token: vec![],
            card_cvc: request.card_cvc.clone(),
            creds_identifier,
            pm_token: None,
            connector_customer_id: None,
            recurring_mandate_payment_data,
            multiple_capture_data: None,
            redirect_response,
            surcharge_details: None,
            frm_message: None,
            payment_link_data: None,
            incremental_authorization_details: None,
            authorizations: vec![],
            authentication: None,
            recurring_details,
            poll_config: None,
            tax_data: None,
            session_id: None,
            service_details: None,
            card_testing_guard_data: None,
            vault_operation: None,
            threeds_method_comp_ind: request.threeds_method_comp_ind.clone(),
            whole_connector_response: None,
            is_manual_retry_enabled: None,
            is_l2_l3_enabled: business_profile.is_l2_l3_enabled,
            external_authentication_data: None,
            client_session_id: None,
            vault_session_details: None,
            external_vault_pmd: None,
            update_request_fields: None,
        };

        let customer_details = Some(CustomerDetails {
            customer_id,
            name: request.name.clone(),
            email: request.email.clone(),
            phone: request.phone.clone(),
            phone_country_code: request.phone_country_code.clone(),
            tax_registration_id: None,
            document_details: customer_document_details,
            date_of_birth: None,
        });

        let get_trackers_response = operations::GetTrackerResponse {
            operation: Box::new(self),
            customer_details,
            payment_data,
            business_profile,
            mandate_type,
        };

        Ok(get_trackers_response)
    }
}

#[async_trait]
impl<F: Clone + Send + Sync> Domain<F, api::PaymentsRequest, PaymentData<F>> for CompleteAuthorize {
    #[instrument(skip_all)]
    async fn fetch_payment_method(
        &self,
        state: &SessionState,
        req: &api::PaymentsRequest,
        platform: &domain::Platform,
        feature_config: &core_utils::FeatureConfig,
        profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
        payment_pre_fetched_info: Option<&operations::PaymentPreFetchedInformation>,
    ) -> RouterResult<operations::PaymentMethodFetchData> {
        let payment_id = req.payment_id.as_ref().get_required_value("payment_id")?;
        let (payment_intent, payment_attempt) = match payment_pre_fetched_info.filter(|info| {
            matches!(payment_id, api::PaymentIdType::PaymentIntentId(id) if id == &info.payment_intent.payment_id)
        }) {
            Some(info) => {
                helpers::validate_payment_profile(
                    profile_id_from_auth_layer,
                    info.payment_intent.profile_id.as_ref(),
                )?;
                (info.payment_intent.clone(), info.payment_attempt.clone())
            }
            None => Box::pin(super::payment_status::get_payment_intent_payment_attempt(
                state,
                payment_id,
                &platform.get_processor().get_processor_merchant_id(),
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
                profile_id_from_auth_layer,
            ))
            .await?,
        };

        let payment_method_info = if let Some(pm_id) = payment_attempt.payment_method_id.as_ref() {
            let payment_method_info = match state
                .store
                .find_payment_method(
                    platform.get_provider().get_key_store(),
                    pm_id,
                    platform.get_processor().get_account().storage_scheme,
                )
                .await
            {
                Ok(pm) => Ok(Some(pm)),
                Err(error)
                    if error.current_context().is_db_not_found()
                        && feature_config.is_payment_method_modular_allowed =>
                {
                    Ok(None)
                }
                Err(error) => Err(error)
                    .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound),
            }?;

            // An existing V1 record must pass the freshness check even after rollout.
            if payment_method_info.as_ref().map_or(
                feature_config.is_payment_method_modular_allowed,
                |pm| {
                    feature_config.should_use_modular_pm_path(
                        Some(pm.version),
                        pm.compatibility_updated_at,
                        Some(pm.last_modified),
                    )
                },
            ) {
                let profile_id = payment_intent
                    .profile_id
                    .as_ref()
                    .get_required_value("profile_id")?;
                Some(
                    Box::pin(pm_transformers::fetch_payment_method_from_modular_service(
                        state, platform, profile_id, pm_id, None, false, false,
                    ))
                    .await?
                    .payment_method,
                )
            } else {
                payment_method_info
            }
        } else {
            None
        };

        Ok(operations::PaymentMethodFetchData {
            payment_intent: Some(payment_intent),
            payment_method_info,
            ..Default::default()
        })
    }

    #[instrument(skip_all)]
    async fn get_or_create_customer_details<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        _request: Option<CustomerDetails>,
        provider: &domain::Provider,
        _initiator: Option<&domain::Initiator>,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
        _mandate_type: Option<mandates::MandateTransactionType>,
    ) -> CustomResult<
        (CompleteAuthorizeOperation<'a, F>, Option<domain::Customer>),
        errors::StorageError,
    > {
        // We only fetch customer here because `connector_customer_id` could be created in CompleteAuthorize
        // and we need the customer object in order to update that in the DB

        let db = &*state.store;
        let merchant_key_store = provider.get_key_store();
        let storage_scheme = provider.get_account().storage_scheme;
        let customer = payment_data
            .get_payment_intent()
            .customer_id
            .as_ref()
            .async_map(|customer_id| async {
                let use_merchant_reference_id =
                    helpers::should_use_merchant_reference_id_as_customer_id(
                        state,
                        &dimensions
                            .without_profile_id()
                            .without_processor_merchant_id()
                            .with_organization_id(provider.get_account().organization_id.clone()),
                        Some(customer_id),
                    )
                    .await;
                // We allow CompleteAuthorize even if customer has been redacted
                db.find_customer_optional_with_redacted_customer_details_by_customer_id_merchant_id(
                    customer_id,
                    &merchant_key_store.merchant_id,
                    merchant_key_store,
                    storage_scheme,
                    use_merchant_reference_id,
                )
                .await
            })
            .await
            .transpose()?
            .flatten();

        Ok((Box::new(self), customer))
    }

    #[instrument(skip_all)]
    async fn make_pm_data<'a>(
        &'a self,
        state: &'a SessionState,
        payment_data: &mut PaymentData<F>,
        storage_scheme: storage_enums::MerchantStorageScheme,
        platform: &domain::Platform,
        business_profile: &domain::Profile,
        should_retry_with_pan: bool,
    ) -> RouterResult<(
        CompleteAuthorizeOperation<'a, F>,
        Option<domain::PaymentMethodData>,
        Option<String>,
    )> {
        let (op, payment_method_data, pm_id) = Box::pin(helpers::make_pm_data(
            Box::new(self),
            state,
            payment_data,
            platform,
            storage_scheme,
            business_profile,
            should_retry_with_pan,
        ))
        .await?;
        Ok((op, payment_method_data, pm_id))
    }

    #[instrument(skip_all)]
    async fn add_task_to_process_tracker<'a>(
        &'a self,
        _state: &'a SessionState,
        _payment_attempt: &storage::PaymentAttempt,
        _requeue: bool,
        _schedule_time: Option<time::PrimitiveDateTime>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        Ok(())
    }

    async fn get_connector<'a>(
        &'a self,
        _processor: &domain::Processor,
        state: &SessionState,
        request: &api::PaymentsRequest,
        _payment_intent: &storage::PaymentIntent,
    ) -> CustomResult<api::ConnectorChoice, errors::ApiErrorResponse> {
        // Use a new connector in the confirm call or use the same one which was passed when
        // creating the payment or if none is passed then use the routing algorithm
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
impl<F: Clone + Sync> UpdateTracker<F, PaymentData<F>, api::PaymentsRequest> for CompleteAuthorize {
    #[instrument(skip_all)]
    async fn update_trackers<'b>(
        &'b self,
        state: &'b SessionState,
        req_state: ReqState,
        processor: &domain::Processor,
        mut payment_data: PaymentData<F>,
        _frm_suggestion: Option<FrmSuggestion>,
        _header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<(CompleteAuthorizeOperation<'b, F>, PaymentData<F>)>
    where
        F: 'b + Send,
    {
        let storage_scheme = processor.get_storage_scheme();
        let key_store = processor.get_key_store();

        let payment_intent_update = hyperswitch_domain_models::payments::payment_intent::PaymentIntentUpdate::CompleteAuthorizeUpdate {
            shipping_address_id: payment_data.payment_intent.shipping_address_id.clone()
        };

        let db = &*state.store;
        let payment_intent = payment_data.payment_intent.clone();

        let updated_payment_intent = db
            .update_payment_intent(
                payment_intent,
                payment_intent_update,
                key_store,
                storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

        req_state
            .event_context
            .event(AuditEvent::new(AuditEventType::PaymentCompleteAuthorize))
            .with(payment_data.to_event())
            .emit();

        payment_data.payment_intent = updated_payment_intent;
        Ok((Box::new(self), payment_data))
    }
}

impl<F: Send + Clone + Sync> ValidateRequest<F, api::PaymentsRequest, PaymentData<F>>
    for CompleteAuthorize
{
    #[instrument(skip_all)]
    fn validate_request<'a, 'b>(
        &'b self,
        request: &api::PaymentsRequest,
        processor: &'a domain::Processor,
    ) -> RouterResult<(
        CompleteAuthorizeOperation<'b, F>,
        operations::ValidateResult,
    )> {
        let payment_id = request
            .payment_id
            .clone()
            .ok_or(report!(errors::ApiErrorResponse::PaymentNotFound))?;

        let request_merchant_id = request.merchant_id.as_ref();
        helpers::validate_merchant_id(processor.get_account().get_id(), request_merchant_id)
            .change_context(errors::ApiErrorResponse::InvalidDataFormat {
                field_name: "merchant_id".into(),
                expected_format: "merchant_id from merchant account".to_string(),
            })?;

        helpers::validate_payment_method_fields_present(request)?;

        let _mandate_type =
            helpers::validate_mandate(request, payments::is_operation_confirm(self))?;

        helpers::validate_recurring_details_and_token(
            &request.recurring_details,
            &request.payment_token,
            &request.mandate_id,
        )?;

        Ok((
            Box::new(self),
            operations::ValidateResult {
                merchant_id: processor.get_account().get_id().to_owned(),
                payment_id,
                storage_scheme: processor.get_account().storage_scheme,
                requeue: matches!(
                    request.retry_action,
                    Some(api_models::enums::RetryAction::Requeue)
                ),
            },
        ))
    }
}
