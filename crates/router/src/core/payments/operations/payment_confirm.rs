use std::marker::PhantomData;

#[cfg(feature = "v1")]
use api_models::payment_methods::PaymentMethodsData;
use api_models::{
    admin::ExtendedCardInfoConfig,
    enums::FrmSuggestion,
    mandates::RecurringDetails,
    payments::{ExtendedCardInfo, GetAddressFromPaymentMethodData},
};
use async_trait::async_trait;
use common_utils::ext_traits::{AsyncExt, Encode, ValueExt};
use diesel_models::payment_attempt::ConnectorMandateReferenceId as DieselConnectorMandateReferenceId;
use error_stack::{report, ResultExt};
use futures::FutureExt;
use hyperswitch_domain_models::{
    mandates,
    mandates::{ConnectorMandateReferenceId, MandateTransactionType},
    payment_method_data::RecurringDetails as domain_recurring_details,
    payments::{self as domain_payments, payment_intent::PaymentIntentUpdateFields},
    router_request_types::unified_authentication_service,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface};
use router_derive::PaymentOperation;
use router_env::{instrument, logger, tracing};
use tracing_futures::Instrument;
use untrusted_input::IntoUntrustedInner;

use super::{BoxedOperation, Domain, GetTracker, Operation, UpdateTracker, ValidateRequest};
#[cfg(feature = "v1")]
use crate::routes::payments::callback_routes::ConnectorCallbackPath;
use crate::{
    consts,
    core::{
        authentication,
        blocklist::utils as blocklist_utils,
        card_testing_guard::utils as card_testing_guard_utils,
        configs::dimension_state,
        errors::{self, CustomResult, RouterResult, StorageErrorExt},
        mandate::helpers as m_helpers,
        metrics, offer_engine,
        payment_methods::{transformers as pm_transformers, vault},
        payments::{
            self, helpers, multi_currency_processing, operations, populate_installment_details,
            CustomerDetails, OperationSessionGetters, OperationSessionSetters, PaymentAddress,
            PaymentData,
        },
        three_ds_decision_rule,
        unified_authentication_service::{
            self as uas_utils,
            types::{ClickToPay, UnifiedAuthenticationService},
        },
        utils as core_utils,
        utils::create_encrypted_data,
    },
    events::audit_events::{AuditEvent, AuditEventType},
    routes::{app::ReqState, payments::callback_routes::PaymentCallbackRoute, SessionState},
    services,
    types::{
        api::{self, ConnectorCallType, PaymentIdTypeExt},
        domain,
        storage::{self, enums as storage_enums},
        transformers::{ForeignFrom, ForeignInto},
    },
    utils::{self, OptionExt},
};

#[derive(Debug, Clone, Copy, PaymentOperation)]
#[operation(operations = "all", flow = "authorize")]
pub struct PaymentConfirm;

type PaymentConfirmOperation<'b, F> = BoxedOperation<'b, F, api::PaymentsRequest, PaymentData<F>>;

#[async_trait]
impl<F: Send + Clone + Sync> GetTracker<F, PaymentData<F>, api::PaymentsRequest>
    for PaymentConfirm
{
    #[instrument(skip_all)]
    async fn get_trackers<'a>(
        &'a self,
        state: &'a SessionState,
        payment_id: &api::PaymentIdType,
        request: &api::PaymentsRequest,
        platform: &domain::Platform,
        auth_flow: services::AuthFlow,
        _flow_kind: operations::PaymentFlowKind,
        header_payload: &hyperswitch_domain_models::payments::HeaderPayload,
        payment_method_fetch_data: operations::PaymentMethodFetchData,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
        profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
    ) -> RouterResult<operations::GetTrackerResponse<'a, F, api::PaymentsRequest, PaymentData<F>>>
    {
        let operations::PaymentMethodFetchData {
            payment_intent: prefetched_payment_intent,
            payment_method_info: prefetched_payment_method_info,
            payment_method_with_raw_data,
            token_data: prefetched_token_data,
            ..
        } = payment_method_fetch_data;
        let (pre_fetched_intent, pre_fetched_attempt) = match payment_pre_fetched_info {
            Some(info) => (Some(info.payment_intent), Some(info.payment_attempt)),
            None => (None, None),
        };
        let processor_merchant_id = platform.get_processor().get_processor_merchant_id();
        let storage_scheme = platform.get_processor().get_storage_scheme();
        let (currency, amount);

        let payment_id = payment_id
            .get_payment_intent_id()
            .change_context(errors::ApiErrorResponse::PaymentNotFound)?;

        // Stage 1
        let store = &*state.store;
        let m_merchant_id = processor_merchant_id.clone();

        // Parallel calls - level 0
        let mut payment_intent = match pre_fetched_intent.or(prefetched_payment_intent) {
            Some(payment_intent) => {
                helpers::validate_payment_profile(
                    profile_id_from_auth_layer,
                    payment_intent.profile_id.as_ref(),
                )?;
                payment_intent
            }
            None => helpers::find_payment_intent(
                store,
                &payment_id,
                &m_merchant_id,
                platform.get_processor().get_key_store(),
                storage_scheme,
                profile_id_from_auth_layer,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };

        // TODO (#7195): Add platform merchant account validation once client_secret auth is solved

        if let Some(order_details) = &request.order_details {
            helpers::validate_order_details_amount(
                order_details.to_owned(),
                payment_intent.amount,
                false,
            )?;
        }

        helpers::validate_customer_access(&payment_intent, auth_flow, request)?;

        if [
            Some(common_enums::PaymentSource::Webhook),
            Some(common_enums::PaymentSource::ExternalAuthenticator),
        ]
        .contains(&header_payload.payment_confirm_source)
        {
            helpers::validate_payment_status_against_not_allowed_statuses(
                payment_intent.status,
                &[
                    storage_enums::IntentStatus::Cancelled,
                    storage_enums::IntentStatus::Succeeded,
                    storage_enums::IntentStatus::Processing,
                    storage_enums::IntentStatus::RequiresCapture,
                    storage_enums::IntentStatus::RequiresMerchantAction,
                    storage_enums::IntentStatus::Review,
                ],
                "confirm",
            )?;
        } else {
            helpers::validate_payment_status_against_not_allowed_statuses(
                payment_intent.status,
                &[
                    storage_enums::IntentStatus::Cancelled,
                    storage_enums::IntentStatus::Succeeded,
                    storage_enums::IntentStatus::Processing,
                    storage_enums::IntentStatus::RequiresCapture,
                    storage_enums::IntentStatus::RequiresMerchantAction,
                    storage_enums::IntentStatus::RequiresCustomerAction,
                    storage_enums::IntentStatus::Review,
                ],
                "confirm",
            )?;
        }

        helpers::authenticate_client_secret(request.client_secret.as_ref(), &payment_intent)?;

        multi_currency_processing::validate_merchant_only_mcp_fields(
            auth_flow, request, "confirm",
        )?;
        helpers::validate_and_update_settlement_conclusion(
            auth_flow,
            request,
            &mut payment_intent,
            "confirm",
        )?;

        let customer_details =
            helpers::get_customer_details_from_request_or_pm_table(request, None, None)?;

        payment_intent.customer_details = helpers::merge_request_and_intent_customer_data(
            state,
            payment_intent.customer_details,
            &customer_details,
            platform.get_processor(),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to store customer data in payment intent")?;

        // Stage 2
        let attempt_id = payment_intent.active_attempt.get_id();
        let profile_id = payment_intent
            .profile_id
            .clone()
            .get_required_value("profile_id")
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("'profile_id' not set in payment intent")?;

        let profile_state = state.clone();
        let key_store_clone = platform.get_processor().get_key_store().clone();

        // Each fork below gets its own span rather than the caller's. These are
        // spawned side by side and joined together, so under one shared span
        // they are separable only by the order the scheduler picks, and a
        // record/replay comparison pairs them positionally — reading a
        // transposition as a behaviour change. The concurrency was always here;
        // naming each fork writes it down.
        let business_profile_fut = tokio::spawn(
            async move {
                profile_state
                    .accounts_store
                    .find_business_profile_by_profile_id(&key_store_clone, &profile_id)
                    .map(|business_profile_result| {
                        business_profile_result.to_not_found_response(
                            errors::ApiErrorResponse::ProfileNotFound {
                                id: profile_id.get_string_repr().to_owned(),
                            },
                        )
                    })
                    .await
            }
            .instrument(tracing::debug_span!("business_profile")),
        );

        let store = state.store.clone();

        let m_payment_id = payment_intent.payment_id.clone();
        let m_merchant_id = processor_merchant_id.clone();
        let merchant_key_store = platform.get_processor().get_key_store().clone();

        let payment_attempt_fut =
            tokio::spawn(
                async move {
                    match pre_fetched_attempt {
                        Some(attempt) => Ok(attempt),
                        None => store
                            .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                                &m_payment_id,
                                &m_merchant_id,
                                attempt_id.as_str(),
                                storage_scheme,
                                &merchant_key_store,
                            )
                            .map(|x| {
                                x.to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
                            })
                            .await,
                    }
                }
                .instrument(tracing::debug_span!("payment_attempt")),
            );

        let m_merchant_id = processor_merchant_id.clone();
        let m_request_shipping = request.shipping.clone();
        let m_payment_intent_shipping_address_id = payment_intent.shipping_address_id.clone();
        let m_payment_intent_payment_id = payment_intent.payment_id.clone();
        let m_customer_details_customer_id = customer_details.customer_id.clone();
        let m_payment_intent_customer_id = payment_intent.customer_id.clone();
        let m_key_store = platform.get_processor().get_key_store().clone();
        let session_state = state.clone();

        let shipping_address_fut = tokio::spawn(
            async move {
                helpers::create_or_update_address_for_payment_by_request(
                    &session_state,
                    m_request_shipping.as_ref(),
                    m_payment_intent_shipping_address_id.as_deref(),
                    &m_merchant_id,
                    m_payment_intent_customer_id
                        .as_ref()
                        .or(m_customer_details_customer_id.as_ref()),
                    &m_key_store,
                    &m_payment_intent_payment_id,
                    storage_scheme.inner(),
                )
                .await
            }
            .instrument(tracing::debug_span!("shipping_address")),
        );

        let m_merchant_id = processor_merchant_id.clone();
        let m_request_billing = request.billing.clone();
        let m_customer_details_customer_id = customer_details.customer_id.clone();
        let m_payment_intent_customer_id = payment_intent.customer_id.clone();
        let m_payment_intent_billing_address_id = payment_intent.billing_address_id.clone();
        let m_payment_intent_payment_id = payment_intent.payment_id.clone();
        let m_key_store = platform.get_processor().get_key_store().clone();
        let session_state = state.clone();

        let billing_address_fut = tokio::spawn(
            async move {
                helpers::create_or_update_address_for_payment_by_request(
                    &session_state,
                    m_request_billing.as_ref(),
                    m_payment_intent_billing_address_id.as_deref(),
                    &m_merchant_id,
                    m_payment_intent_customer_id
                        .as_ref()
                        .or(m_customer_details_customer_id.as_ref()),
                    &m_key_store,
                    &m_payment_intent_payment_id,
                    storage_scheme.inner(),
                )
                .await
            }
            .instrument(tracing::debug_span!("billing_address")),
        );

        let store = state.clone().store;
        let m_request_merchant_connector_details = request.merchant_connector_details.clone();
        let m_processor = platform.get_processor().clone();

        let config_update_fut = tokio::spawn(
            async move {
                m_request_merchant_connector_details
                    .async_map(|mcd| async {
                        helpers::insert_merchant_connector_creds_to_config(
                            store.as_ref(),
                            &m_processor,
                            mcd,
                        )
                        .await
                    })
                    .map(|x| x.transpose())
                    .await
            }
            .instrument(tracing::debug_span!("config_update")),
        );

        // Based on whether a retry can be performed or not, fetch relevant entities
        let (mut payment_attempt, shipping_address, billing_address, business_profile) =
            match payment_intent.status {
                api_models::enums::IntentStatus::RequiresCustomerAction
                | api_models::enums::IntentStatus::RequiresMerchantAction
                | api_models::enums::IntentStatus::RequiresPaymentMethod
                | api_models::enums::IntentStatus::RequiresConfirmation => {
                    // Normal payment
                    // Parallel calls - level 1
                    let (payment_attempt, shipping_address, billing_address, business_profile, _) =
                        tokio::try_join!(
                            utils::flatten_join_error(payment_attempt_fut),
                            utils::flatten_join_error(shipping_address_fut),
                            utils::flatten_join_error(billing_address_fut),
                            utils::flatten_join_error(business_profile_fut),
                            utils::flatten_join_error(config_update_fut)
                        )?;

                    (
                        payment_attempt,
                        shipping_address,
                        billing_address,
                        business_profile,
                    )
                }
                _ => {
                    // Retry payment
                    let (
                        mut payment_attempt,
                        shipping_address,
                        billing_address,
                        business_profile,
                        _,
                    ) = tokio::try_join!(
                        utils::flatten_join_error(payment_attempt_fut),
                        utils::flatten_join_error(shipping_address_fut),
                        utils::flatten_join_error(billing_address_fut),
                        utils::flatten_join_error(business_profile_fut),
                        utils::flatten_join_error(config_update_fut)
                    )?;

                    let attempt_type = helpers::get_attempt_type(
                        &payment_intent,
                        &payment_attempt,
                        business_profile.is_manual_retry_enabled,
                        business_profile.get_order_fulfillment_time(),
                        request.payment_token.is_some(),
                        "confirm",
                    )?;

                    // 3
                    (payment_intent, payment_attempt) =
                        Box::pin(attempt_type.modify_payment_intent_and_payment_attempt(
                            request,
                            payment_intent,
                            payment_attempt,
                            state,
                            platform.get_processor().get_key_store(),
                            storage_scheme,
                        ))
                        .await?;

                    (
                        payment_attempt,
                        shipping_address,
                        billing_address,
                        business_profile,
                    )
                }
            };

        payment_intent.order_details = request
            .get_order_details_as_value()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to convert order details to value")?
            .or(payment_intent.order_details);

        payment_intent.setup_future_usage = request
            .setup_future_usage
            .or(payment_intent.setup_future_usage);
        // The SDK submits the list token, not recurring_details. Reuse the saved
        // card path only for the payment that offered checkout without a CVV.
        let listed_card = match prefetched_token_data.as_ref() {
            Some(storage::PaymentTokenData::PermanentCard(card))
                if card.processor_token_payment_id.as_ref() == Some(&payment_intent.payment_id)
                    && request.off_session.or(payment_intent.off_session) != Some(true)
                    && payment_intent.setup_future_usage.is_none()
                    && request.mandate_data.is_none()
                    && request.customer_acceptance.is_none()
                    && request.card_cvc.is_none()
                    && request
                        .payment_method_data
                        .as_ref()
                        .and_then(|data| data.payment_method_data.as_ref())
                        .is_none_or(|data| {
                            matches!(data, api::PaymentMethodData::CardToken(token)
                            if token.card_cvc.is_none() && token.card_cvc_token.is_none())
                        }) =>
            {
                card.payment_method_id.as_ref()
            }
            _ => None,
        };
        let saved_request = listed_card.map(|id| api::PaymentsRequest {
            recurring_details: Some(RecurringDetails::PaymentMethodId(id.clone())),
            off_session: Some(false),
            customer_id: request
                .customer_id
                .clone()
                .or_else(|| payment_intent.customer_id.clone()),
            payment_token: None,
            // An empty SDK card_token must not replace the saved card's expiry.
            payment_method_data: request.payment_method_data.as_ref().map(|data| {
                api::PaymentMethodDataRequest {
                    payment_method_data: None,
                    billing: data.billing.clone(),
                }
            }),
            ..request.clone()
        });
        let request = saved_request.as_ref().unwrap_or(request);
        let prefetched_token_data = prefetched_token_data.filter(|_| saved_request.is_none());
        let saved_card_cit = request.off_session == Some(false)
            && matches!(
                request.recurring_details,
                Some(RecurringDetails::PaymentMethodId(_))
            );
        if saved_card_cit {
            if payment_intent.setup_future_usage.is_some() {
                return Err(errors::ApiErrorResponse::PreconditionFailed {
                    message: "Omit `setup_future_usage` when paying with a saved card".into(),
                }
                .into());
            }
            // The selected card replaces any token and payment method from creation.
            payment_attempt.payment_token = None;
            payment_attempt.payment_method_id = None;
            payment_intent.off_session = request.off_session;
            payment_attempt.is_stored_credential = Some(true);
        }

        // An attempt created without setup_future_usage (create with confirm=false, then confirm
        // with off_session) picks it up from the intent, as new retry attempts do. Connector
        // requests use the same applied-usage fallback helper; this lets decisions made
        // before the connector call, such as connector customer creation, see the same value.
        payment_attempt.setup_future_usage_applied =
            payment_attempt.get_setup_future_usage_with_fallback(&payment_intent);

        payment_intent.psd2_sca_exemption_type = request
            .psd2_sca_exemption_type
            .or(payment_intent.psd2_sca_exemption_type);

        let browser_info = request
            .browser_info
            .clone()
            .or(payment_attempt.browser_info)
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "browser_info".into(),
            })?;
        let customer_acceptance = request.customer_acceptance.clone().or(payment_attempt
            .customer_acceptance
            .clone()
            .map(|customer_acceptance| {
                customer_acceptance
                    .expose()
                    .parse_value("CustomerAcceptance")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed while deserializing customer_acceptance")
            })
            .transpose()?);

        let recurring_details = request.recurring_details.clone();

        let (mandate_reference_id_from_recurring_details, payment_method_recurring_details) =
            match recurring_details
                .clone()
                .map(domain_recurring_details::from)
                .and_then(|details| {
                    details.get_mandate_reference_id_and_payment_method_data_for_proxy_flow()
                }) {
                Some((mandate_reference_id, payment_method_recurring_details)) => (
                    Some(mandate_reference_id),
                    Some(payment_method_recurring_details),
                ),
                None => (None, None),
            };

        helpers::validate_card_data(
            request
                .payment_method_data
                .as_ref()
                .and_then(|pmd| pmd.payment_method_data.clone()),
        )?;

        payment_attempt.browser_info = browser_info;

        payment_attempt.payment_experience = request
            .payment_experience
            .or(payment_attempt.payment_experience);

        payment_attempt.capture_method = request.capture_method.or(payment_attempt.capture_method);

        payment_attempt.customer_acceptance = request
            .customer_acceptance
            .clone()
            .map(|customer_acceptance| customer_acceptance.encode_to_value())
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed while encoding customer_acceptance to value")?
            .map(hyperswitch_masking::Secret::new)
            .or(payment_attempt.customer_acceptance);

        currency = payment_attempt.currency.get_required_value("currency")?;
        amount = payment_attempt.get_total_amount().into();

        helpers::validate_customer_id_mandatory_cases(
            request.setup_future_usage.is_some(),
            payment_intent
                .customer_id
                .as_ref()
                .or(customer_details.customer_id.as_ref()),
        )?;

        let creds_identifier = request
            .merchant_connector_details
            .as_ref()
            .map(|mcd| mcd.creds_identifier.to_owned());

        payment_intent.shipping_address_id =
            shipping_address.as_ref().map(|i| i.address_id.clone());
        payment_intent.billing_address_id = billing_address.as_ref().map(|i| i.address_id.clone());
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
        payment_intent.metadata = request
            .metadata
            .clone()
            .into_untrusted_inner()
            .or(payment_intent.metadata);
        payment_intent.frm_metadata = request
            .frm_metadata
            .clone()
            .into_untrusted_inner()
            .or(payment_intent.frm_metadata);
        payment_intent.request_incremental_authorization = request
            .request_incremental_authorization
            .map(|request_incremental_authorization| {
                core_utils::get_request_incremental_authorization_value(
                    Some(request_incremental_authorization),
                    payment_attempt.capture_method,
                )
            })
            .unwrap_or(Ok(payment_intent.request_incremental_authorization))?;
        payment_intent.enable_avs_check =
            request.enable_avs_check.or(payment_intent.enable_avs_check);
        payment_intent.enable_account_name_verification = request
            .enable_account_name_verification
            .or(payment_intent.enable_account_name_verification);
        payment_intent.enable_partial_authorization = request
            .enable_partial_authorization
            .or(payment_intent.enable_partial_authorization);
        payment_attempt.business_sub_label = request
            .business_sub_label
            .clone()
            .or(payment_attempt.business_sub_label);

        let n_request_payment_method_data = request
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.payment_method_data.clone())
            .map(domain::PaymentMethodData::from)
            .or(payment_method_recurring_details.clone())
            .or_else(|| {
                payment_method_with_raw_data
                    .as_ref()
                    .and_then(|payment_method| payment_method.raw_payment_method_data.clone())
            });

        let store = state.clone().store;
        let superposition_service = state.superposition_service.clone();
        let profile_id = payment_intent
            .profile_id
            .clone()
            .get_required_value("profile_id")
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("'profile_id' not set in payment intent")?;
        let customer_id = payment_intent.customer_id.clone();
        let additional_pm_data_dimensions = dimensions.with_profile_id(profile_id.clone());

        let additional_pm_data_fut = tokio::spawn(
            async move {
                Ok(n_request_payment_method_data
                    .async_map(|payment_method_data| async move {
                        helpers::get_additional_payment_data(
                            &payment_method_data,
                            store.as_ref(),
                            superposition_service.as_ref(),
                            &additional_pm_data_dimensions,
                            customer_id.as_ref(),
                            None,
                        )
                        .await
                    })
                    .await)
            }
            .instrument(tracing::debug_span!("additional_pm_data")),
        );

        let use_saved_pm_billing = helpers::should_use_saved_payment_method_billing(
            state,
            dimensions,
            platform.get_processor().get_account().get_id(),
            billing_address
                .as_ref()
                .map(hyperswitch_domain_models::address::Address::from)
                .is_some_and(|billing| billing.has_location_details()),
        )
        .await;

        let n_payment_method_billing_address_id =
            payment_attempt.payment_method_billing_address_id.clone();

        // A payment created with a saved payment method and no billing already has the saved
        // billing persisted on the attempt, so overwrite it with the request billing when that is preferred.
        let should_replace_persisted_saved_billing = !use_saved_pm_billing
            && n_payment_method_billing_address_id.is_some()
            && (request.payment_token.is_some() || payment_attempt.payment_token.is_some());

        let n_request_payment_method_billing_address = request
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.billing.clone())
            .or(payment_method_with_raw_data
                .clone()
                .filter(|_| use_saved_pm_billing)
                .and_then(|pm| {
                    pm.payment_method
                        .payment_method_billing_address
                        .clone()
                        .map(|decrypted_data| decrypted_data.into_inner().expose())
                        .and_then(|decrypted_value| {
                            decrypted_value
                                .parse_value("payment method billing address")
                                .ok()
                        })
                }))
            .or(billing_address
                .as_ref()
                .filter(|_| should_replace_persisted_saved_billing)
                .map(hyperswitch_domain_models::address::Address::from)
                .map(api_models::payments::Address::from));
        let m_payment_intent_customer_id = payment_intent.customer_id.clone();
        let m_payment_intent_payment_id = payment_intent.payment_id.clone();
        let m_key_store = platform.get_processor().get_key_store().clone();
        let m_customer_details_customer_id = customer_details.customer_id.clone();
        let m_merchant_id = processor_merchant_id.clone();
        let session_state = state.clone();

        let payment_method_billing_future = tokio::spawn(
            async move {
                helpers::create_or_update_address_for_payment_by_request(
                    &session_state,
                    n_request_payment_method_billing_address.as_ref(),
                    n_payment_method_billing_address_id.as_deref(),
                    &m_merchant_id,
                    m_payment_intent_customer_id
                        .as_ref()
                        .or(m_customer_details_customer_id.as_ref()),
                    &m_key_store,
                    &m_payment_intent_payment_id,
                    storage_scheme.inner(),
                )
                .await
            }
            .instrument(tracing::debug_span!("payment_method_billing")),
        );

        // A card collected in this checkout comes as a token too: volatile, or saved with the
        // customer acceptance given at collection and not yet used in a payment. Like a card in the
        // request, it is not a saved card.
        let saved_payment_method_token = request.payment_token.clone().filter(|_| {
            payment_method_with_raw_data.as_ref().is_none_or(|pm| {
                !(pm.payment_method.is_pm_volatile()
                    || (pm.payment_method.status == common_enums::PaymentMethodStatus::New
                        && pm.payment_method.customer_acceptance.is_some()))
            })
        });

        let mandate_type = m_helpers::get_mandate_type(
            request.mandate_data.clone(),
            request.off_session,
            payment_intent.setup_future_usage,
            customer_acceptance.clone(),
            saved_payment_method_token,
            payment_attempt.payment_method.or(request.payment_method),
        )
        .change_context(errors::ApiErrorResponse::MandateValidationFailed {
            reason: "Expected one out of recurring_details and mandate_data but got both".into(),
        })?;

        let m_state = state.clone();
        let m_mandate_type = mandate_type;
        let m_platform = platform.clone();
        let m_request = request.clone();

        let payment_intent_customer_id = payment_intent.customer_id.clone();
        let m_payment_method_info = prefetched_payment_method_info.clone();

        let mandate_details_fut = tokio::spawn(
            async move {
                Box::pin(helpers::get_token_pm_type_mandate_details(
                    &m_state,
                    &m_request,
                    m_mandate_type,
                    &m_platform,
                    None,
                    payment_intent_customer_id.as_ref(),
                    m_payment_method_info,
                ))
                .await
            }
            .instrument(tracing::debug_span!("mandate_details")),
        );

        // Parallel calls - level 2
        let (mandate_details, additional_pm_info, payment_method_billing) = tokio::try_join!(
            utils::flatten_join_error(mandate_details_fut),
            utils::flatten_join_error(additional_pm_data_fut),
            utils::flatten_join_error(payment_method_billing_future),
        )?;

        let additional_pm_data = additional_pm_info.transpose()?.flatten();

        let m_helpers::MandateGenericData {
            token,
            payment_method,
            payment_method_type,
            mandate_data,
            recurring_mandate_payment_data,
            mandate_connector,
            payment_method_info,
            fetched_mandate: _,
        } = mandate_details;

        let token = token.or_else(|| payment_attempt.payment_token.clone());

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

        //fetch for repeat cit using payment token

        let payment_method_info = payment_method_info.or(prefetched_payment_method_info);
        let feature_config = core_utils::get_feature_config(state, platform, dimensions).await;
        let is_modular_payment_method_flow = payment_method_info.as_ref().is_some_and(|pm| {
            feature_config.should_use_modular_pm_path(
                Some(pm.version),
                pm.compatibility_updated_at,
                Some(pm.last_modified),
            )
        });
        let (token_data, payment_method_info) = if is_modular_payment_method_flow {
            // Saved wallets still need their token context for connector mandate routing.
            // Card tokens continue to be handled using the modular raw payment data.
            (
                prefetched_token_data
                    .filter(|data| matches!(data, storage::PaymentTokenData::WalletToken(_))),
                payment_method_info,
            )
        } else {
            self.resolve_legacy_token_payment_method_context(
                state,
                platform,
                prefetched_token_data,
                payment_method_info,
                token.clone(),
                payment_method.or(payment_attempt.payment_method),
            )
            .await?
        };

        // A payment token or payment method id must not let one customer pay with another
        // customer's saved payment method.
        if let Some(payment_method) = payment_method_info.as_ref() {
            helpers::validate_payment_method_customer(
                state,
                platform.get_provider(),
                payment_method,
                payment_intent.customer_id.as_ref(),
                customer_details.customer_id.as_ref(),
            )
            .await?;
        }

        let additional_pm_data_from_locker = if let Some(ref pm) = payment_method_info {
            let card_detail_from_locker: Option<api::CardDetailFromLocker> = pm
                .payment_method_data
                .clone()
                .map(|x| x.into_inner().expose())
                .and_then(|v| {
                    v.parse_value("PaymentMethodsData")
                        .map_err(|err| {
                            router_env::logger::info!(
                                "PaymentMethodsData deserialization failed: {:?}",
                                err
                            )
                        })
                        .ok()
                })
                .and_then(|pmd| match pmd {
                    PaymentMethodsData::Card(crd) => Some(api::CardDetailFromLocker::from(crd)),
                    _ => None,
                });

            card_detail_from_locker.map(|card_details| {
                let additional_data = card_details.into();
                api_models::payments::AdditionalPaymentData::Card(Box::new(additional_data))
            })
        } else {
            None
        };
        // Modular payment methods keep raw payment data separate from the domain payment method.
        // Persist only the derived supplementary data, falling back to the legacy locker metadata.
        let additional_pm_data_to_persist = if payment_method_with_raw_data.is_some() {
            additional_pm_data
                .as_ref()
                .or(additional_pm_data_from_locker.as_ref())
        } else {
            additional_pm_data_from_locker.as_ref()
        };
        if let Some(additional_pm_data) = additional_pm_data_to_persist {
            payment_attempt.payment_method_data = Some(
                Encode::encode_to_value(additional_pm_data)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to encode additional pm data")?,
            );
        }

        payment_attempt.payment_method = payment_method.or(payment_attempt.payment_method);

        let payment_method_type = Option::<api_models::enums::PaymentMethodType>::foreign_from((
            payment_method_type,
            additional_pm_data.as_ref(),
            payment_method,
        ));

        payment_attempt.payment_method_type = payment_method_type
            .or(payment_attempt.payment_method_type)
            .or(payment_method_info
                .as_ref()
                .and_then(|pm_info| pm_info.get_payment_method_subtype()));

        // The operation merges mandate data from both request and payment_attempt
        let setup_mandate = mandate_data.map(|mut sm| {
            sm.mandate_type = payment_attempt.mandate_details.clone().or(sm.mandate_type);
            sm.update_mandate_id = payment_attempt
                .mandate_data
                .clone()
                .and_then(|mandate| mandate.update_mandate_id)
                .or(sm.update_mandate_id);
            sm
        });

        let mandate_details_present =
            payment_attempt.mandate_details.is_some() || request.mandate_data.is_some();
        helpers::validate_mandate_data_and_future_usage(
            payment_intent.setup_future_usage,
            mandate_details_present,
        )?;

        let payment_method_data_from_request =
            request
                .payment_method_data
                .as_ref()
                .and_then(|request_payment_method_data| {
                    request_payment_method_data.payment_method_data.clone()
                });

        let payment_method_data = payment_method_with_raw_data
            .clone()
            .and_then(|pm| pm.raw_payment_method_data)
            .or(payment_method_data_from_request.map(Into::into))
            .or(payment_method_recurring_details.clone())
            .map(|payment_method_data| {
                if let Some(additional_pm_data) = additional_pm_data {
                    payment_method_data.apply_additional_payment_data(additional_pm_data)
                } else {
                    payment_method_data
                }
            });

        payment_attempt.payment_method_billing_address_id = payment_method_billing
            .as_ref()
            .map(|payment_method_billing| payment_method_billing.address_id.clone());

        let address = PaymentAddress::new(
            shipping_address.as_ref().map(From::from),
            billing_address.as_ref().map(From::from),
            payment_method_billing.as_ref().map(From::from),
            business_profile.use_billing_as_payment_method_billing,
        );

        let payment_method_data_billing = request
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.payment_method_data.as_ref())
            .and_then(|payment_method_data_billing| {
                payment_method_data_billing.get_billing_address()
            })
            .map(From::from);
        let pm_pmd_billing = payment_method_info
            .as_ref()
            .filter(|_| use_saved_pm_billing)
            .and_then(|pm| {
                pm.payment_method_billing_address
                    .clone()
                    .map(|decrypted_data| decrypted_data.into_inner().expose())
                    .and_then(|decrypted_value| {
                        decrypted_value
                            .parse_value::<hyperswitch_domain_models::address::Address>(
                                "payment method billing address",
                            )
                            .ok()
                    })
            });

        // A saved card's holder name fills a missing billing name, as the card holder name of a
        // card in the request does.
        let card_holder_billing = payment_method_with_raw_data
            .as_ref()
            .and_then(|pm| match &pm.raw_payment_method_data {
                Some(domain::PaymentMethodData::CardWithOptionalCVC(card)) => {
                    card.get_billing_address()
                }
                _ => None,
            })
            .map(hyperswitch_domain_models::address::Address::from);

        // billing address from request body has the highest priority followed by billing address from raw pm data and then billing address from payment_attempt
        let pmd_address = payment_method_data_billing
            .or(pm_pmd_billing)
            .map(|billing| billing.unify_address(card_holder_billing.as_ref()))
            .or(card_holder_billing);

        let unified_address = address.unify_with_payment_method_data_billing(pmd_address);

        // If processor_payment_token is passed in request then populating the same in PaymentData
        let mandate_id = request
            .recurring_details
            .as_ref()
            .and_then(|recurring_details| match recurring_details {
                RecurringDetails::ProcessorPaymentToken(token) => {
                    payment_intent.is_payment_processor_token_flow = Some(true);
                    Some(mandates::MandateIds {
                        mandate_id: None,
                        mandate_reference_id: Some(
                            mandates::MandateReferenceId::ConnectorMandateId(
                                ConnectorMandateReferenceId::from(token),
                            ),
                        ),
                    })
                }
                RecurringDetails::CardWithLimitedData(_)
                | RecurringDetails::NetworkTransactionIdAndNetworkTokenDetails(_)
                | RecurringDetails::NetworkTransactionIdAndDecryptedWalletTokenDetails(_)
                | RecurringDetails::NetworkTransactionIdAndVaultCardDetails(_)
                | RecurringDetails::NetworkTokenWithVaultCardFallback(_)
                | RecurringDetails::NetworkTransactionIdAndCardDetails(_) => {
                    Some(mandates::MandateIds {
                        mandate_id: None,
                        mandate_reference_id: mandate_reference_id_from_recurring_details,
                    })
                }
                RecurringDetails::PaymentMethodId(_) | RecurringDetails::MandateId(_) => None,
            });

        let pmt_order_tax_amount = payment_intent.tax_details.clone().and_then(|tax| {
            if tax.payment_method_type.clone().map(|a| a.pmt) == payment_attempt.payment_method_type
            {
                tax.payment_method_type.map(|a| a.order_tax_amount)
            } else {
                None
            }
        });

        let order_tax_amount = pmt_order_tax_amount.or_else(|| {
            payment_intent
                .tax_details
                .clone()
                .and_then(|tax| tax.default.map(|a| a.order_tax_amount))
        });

        if !payment_intent.is_settlement_conclusion_applied() {
            payment_attempt
                .net_amount
                .set_order_tax_amount(order_tax_amount);
        }

        payment_attempt.connector_mandate_detail = Some(
            DieselConnectorMandateReferenceId::foreign_from(ConnectorMandateReferenceId::new(
                None,
                None,
                None, // update_history
                None, // mandate_metadata
                Some(common_utils::generate_id_with_len(
                    consts::CONNECTOR_MANDATE_REQUEST_REFERENCE_ID_LENGTH,
                )), // connector_mandate_request_reference_id
                None,
            )),
        );

        //setting vault operation to existing vault data if raw payment method data is present in pm_info
        let vault_operation =
            payment_method_with_raw_data.and_then(|pm| match pm.raw_payment_method_data {
                Some(domain::PaymentMethodData::Card(card)) => {
                    Some(domain_payments::VaultOperation::ExistingVaultData(
                        domain_payments::VaultData::Card(card),
                    ))
                }
                _ => None,
            });

        payment_attempt.installment_data = request.installment_data.clone().map(Into::into);

        let payment_data = PaymentData {
            capture_feature_metadata: None,
            flow: PhantomData,
            previous_db_records: (payment_attempt.clone(), payment_intent.clone()),
            payment_intent,
            payment_attempt,
            currency,
            amount,
            mandate_id: mandate_id.clone(),
            mandate_connector,
            setup_mandate,
            customer_acceptance,
            token,
            address: unified_address,
            token_data,
            confirm: request.confirm,
            payment_method_data,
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
            redirect_response: None,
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
            service_details: request.ctp_service_details.clone(),
            card_testing_guard_data: None,
            vault_operation,
            threeds_method_comp_ind: None,
            whole_connector_response: None,
            is_manual_retry_enabled: business_profile.is_manual_retry_enabled,
            is_l2_l3_enabled: business_profile.is_l2_l3_enabled,
            external_authentication_data: request.three_ds_data.clone(),
            client_session_id: None,
            vault_session_details: None,
            external_vault_pmd: None,
            update_request_fields: None,
        };

        let payment_data = Box::pin(apply_offer_engine_offer(
            state,
            request,
            platform,
            payment_data,
        ))
        .await?;

        let get_trackers_response = operations::GetTrackerResponse {
            operation: Box::new(self),
            customer_details: Some(customer_details),
            payment_data,
            business_profile,
            mandate_type,
        };

        Ok(get_trackers_response)
    }

    async fn validate_request_with_state(
        &self,
        state: &SessionState,
        request: &api::PaymentsRequest,
        payment_data: &mut PaymentData<F>,
        business_profile: &domain::Profile,
        dimensions: &dimension_state::DimensionsWithProcessorMerchantIdAndOrgIdAndProfileId,
    ) -> RouterResult<()> {
        let payment_method_data: Option<&api_models::payments::PaymentMethodData> = request
            .payment_method_data
            .as_ref()
            .and_then(|request_payment_method_data| {
                request_payment_method_data.payment_method_data.as_ref()
            });

        let customer_id = &payment_data.payment_intent.customer_id;

        match payment_method_data {
            Some(api_models::payments::PaymentMethodData::Card(card)) => {
                payment_data.card_testing_guard_data =
                    card_testing_guard_utils::validate_card_testing_guard_checks(
                        state,
                        request.browser_info.as_ref(),
                        card.card_number.clone(),
                        customer_id,
                        business_profile,
                        dimensions,
                    )
                    .await?;
                Ok(())
            }
            Some(api_models::payments::PaymentMethodData::CardWithNoCVC(card)) => {
                payment_data.card_testing_guard_data =
                    card_testing_guard_utils::validate_card_testing_guard_checks(
                        state,
                        request.browser_info.as_ref(),
                        card.card_number.clone(),
                        customer_id,
                        business_profile,
                        dimensions,
                    )
                    .await?;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[async_trait]
impl<F: Clone + Send + Sync> Domain<F, api::PaymentsRequest, PaymentData<F>> for PaymentConfirm {
    #[instrument(skip_all)]
    async fn get_or_create_customer_details<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        request: Option<CustomerDetails>,
        provider: &domain::Provider,
        initiator: Option<&domain::Initiator>,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
        mandate_type: Option<MandateTransactionType>,
    ) -> CustomResult<
        (PaymentConfirmOperation<'a, F>, Option<domain::Customer>),
        errors::StorageError,
    > {
        let (operation, customer) = match provider.get_account().merchant_account_type {
            common_enums::MerchantAccountType::Standard => {
                helpers::create_customer_if_not_exist(
                    state,
                    Box::new(self),
                    payment_data,
                    request.clone(),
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
                .await?
                .map(|cust| {
                    payment_data
                        .payment_intent
                        .customer_id
                        .as_ref()
                        .is_some_and(|existing_id| existing_id != cust.get_id())
                        .then_some(errors::StorageError::ValueNotFound(
                            "Customer id mismatch between payment intent and request".to_string(),
                        ))
                        .map_or(Ok(()), Err)?;
                    Ok(cust)
                })
                .transpose()
                .map_err(|e: errors::StorageError| report!(e))?;
                let op: PaymentConfirmOperation<'a, F> = Box::new(self);
                Ok((op, customer))
            }
            common_enums::MerchantAccountType::Connected => {
                Err(errors::StorageError::ValueNotFound(
                    "Connected merchant cannot be a provider".to_string(),
                )
                .into())
            }
        }?;
        // When no document details is passed in request but customer_id is passed, use that customers document details from customers table
        if let Some(doc_details) = request
            .filter(|req| req.customer_id.is_some() && req.document_details.is_none())
            .and_then(|_| customer.as_ref().and_then(|c| c.document_details.clone()))
        {
            let encrypted_customer_details = core_utils::update_intent_customer_documents(
                payment_data.get_payment_intent(),
                Some(doc_details),
                mandate_type,
                state,
                provider.get_key_store(),
                payment_data
                    .payment_method_info
                    .as_ref()
                    .and_then(|pm| pm.customer_details.clone()),
            )
            .await
            .change_context(errors::StorageError::EncryptionError)?;
            payment_data.set_document_details_in_intent(encrypted_customer_details);
        }
        Ok((operation, customer))
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn update_customer<'a>(
        &'a self,
        state: &'a SessionState,
        provider: &domain::Provider,
        customer: Option<domain::Customer>,
        updated_customer: Option<storage::CustomerUpdate>,
    ) -> RouterResult<Option<domain::Customer>> {
        match (customer, updated_customer) {
            (Some(customer), Some(updated_customer)) => state
                .store
                .update_customer_by_customer_id_merchant_id(
                    customer.get_id().to_owned(),
                    customer.merchant_id.to_owned(),
                    customer,
                    updated_customer,
                    provider.get_key_store(),
                    provider.get_account().storage_scheme,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to update CustomerConnector in customer")
                .map(Some),
            (customer, _) => Ok(customer),
        }
    }

    #[instrument(skip_all)]
    async fn create_payment_method(
        &self,
        state: &SessionState,
        req: &api::PaymentsRequest,
        platform: &domain::Platform,
        payment_data: &mut PaymentData<F>,
        customer: Option<&domain::Customer>,
        business_profile: &domain::Profile,
        feature_config: &core_utils::FeatureConfig,
    ) -> RouterResult<()> {
        match feature_config.is_payment_method_modular_allowed {
            true => {
                if req.customer_acceptance.is_some()
                    || req
                        .mandate_data
                        .as_ref()
                        .is_some_and(|mandate_data| mandate_data.customer_acceptance.is_some())
                {
                    logger::info!("Organization is eligible for PM Modular Service, proceeding to create payment method using PM Modular Service.");
                    //check for req.payment_method_data, if card, create payment method with pm service
                    match req
                        .payment_method_data
                        .as_ref()
                        .and_then(|pmd| pmd.payment_method_data.as_ref())
                    {
                        Some(api_models::payments::PaymentMethodData::Card(_))
                        | Some(api_models::payments::PaymentMethodData::CardWithNoCVC(_))
                        | Some(api_models::payments::PaymentMethodData::BankDebit(_))
                        | Some(api_models::payments::PaymentMethodData::Wallet(_))
                        | Some(api_models::payments::PaymentMethodData::BankRedirect(_)) => {
                            let should_create = match req
                                .payment_method_data
                                .as_ref()
                                .and_then(|pmd| pmd.payment_method_data.as_ref())
                            {
                                Some(api_models::payments::PaymentMethodData::Wallet(
                                    wallet_data,
                                )) => {
                                    let payment_method_token =
                                        payment_data.get_payment_method_token().cloned();
                                    let is_decrypted_flow = payment_method_token
                                        .map(|pmt| pmt.is_decrypted_flow())
                                        .unwrap_or(false)
                                        || wallet_data.is_decrypted_flow();

                                    is_decrypted_flow
                                        || req
                                            .setup_future_usage
                                            .or(payment_data.payment_intent.setup_future_usage)
                                            == Some(common_enums::FutureUsage::OffSession)
                                }
                                Some(api_models::payments::PaymentMethodData::Card(_))
                                | Some(api_models::payments::PaymentMethodData::CardWithNoCVC(_))
                                | Some(api_models::payments::PaymentMethodData::BankRedirect(_))
                                | Some(api_models::payments::PaymentMethodData::BankDebit(_)) => {
                                    true
                                }
                                _ => false,
                            };

                            if should_create {
                                let payment_method = req.payment_method.ok_or(
                                    errors::ApiErrorResponse::MissingRequiredField {
                                        field_name: "payment_method".into(),
                                    },
                                )?;

                                let payment_method_token =
                                    payment_data.get_payment_method_token().cloned();

                                let payment_method_data =
                                    match (payment_method, payment_method_token.is_some()) {
                                        (common_enums::PaymentMethod::Wallet, true) => {
                                            let data = req
                                            .payment_method_data
                                            .as_ref()
                                            .and_then(|pmd| pmd.payment_method_data.clone())
                                            .zip(payment_method_token)
                                            .ok_or(errors::ApiErrorResponse::MissingRequiredField {
                                                field_name: "payment_method_data".into(),
                                            })?;

                                            domain::PaymentMethodData::try_from(data)
                                                .change_context(
                                                errors::ApiErrorResponse::MissingRequiredField {
                                                    field_name: "payment_method_data".into(),
                                                },
                                            )?
                                        }
                                        _ => req
                                            .payment_method_data
                                            .as_ref()
                                            .and_then(|pmd| pmd.payment_method_data.clone())
                                            .map(From::from)
                                            .ok_or(
                                                errors::ApiErrorResponse::MissingRequiredField {
                                                    field_name: "payment_method_data".into(),
                                                },
                                            )?,
                                    };

                                let customer =
                                    customer.ok_or(errors::ApiErrorResponse::CustomerNotFound)?;
                                let global_customer_id =
                                    customer.get_global_id().cloned().get_required_value("id")?;

                                match pm_transformers::create_payment_method_in_modular_service(
                                    state,
                                    platform.get_provider().get_account().get_id(),
                                    platform.get_processor().get_account().get_id(),
                                    business_profile.get_id(),
                                    payment_method,
                                    req.payment_method_type,
                                    payment_method_data,
                                    payment_data.address.get_payment_method_billing().cloned(),
                                    global_customer_id,
                                    business_profile.is_network_tokenization_enabled,
                                )
                                .await
                                {
                                    Ok(pm_info) => {
                                        logger::info!(
                                            "Payment method created in PM Modular service successfully"
                                        );
                                        payment_data.set_payment_method_id_in_attempt(Some(
                                            pm_info.get_id().clone(),
                                        ));
                                        payment_data.set_payment_method_info(Some(pm_info));
                                    }
                                    Err(err) => {
                                        // Non-fatal by design: the payment proceeds without a
                                        // saved payment method, so this error log is the only
                                        // trace that saving was attempted and failed.
                                        logger::error!(
                                            error=?err,
                                            payment_id=%payment_data.payment_intent.payment_id.get_string_repr(),
                                            merchant_id=%platform.get_processor().get_account().get_id().get_string_repr(),
                                            profile_id=%business_profile.get_id().get_string_repr(),
                                            "Error creating payment method in PM Modular service; continuing payment without saved payment method"
                                        );
                                    }
                                }
                            } else {
                                logger::info!("Skipping wallet PM creation - setup_future_usage is not off_session");
                            }
                        }
                        _ => {
                            logger::info!("No supported payment method data found for creating payment method in PM Modular service.");
                        }
                    };

                    Ok(())
                } else {
                    logger::info!("Skipping create payment method in PM Modular Service as customer acceptance is not present in the request.");
                    Ok(())
                }
            }
            false => {
                logger::info!("Organization is not eligible for PM Modular Service, skipping create payment method.");
                Ok(())
            }
        }
    }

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
        let payment_id = req
            .payment_id
            .as_ref()
            .get_required_value("payment_id")?
            .get_payment_intent_id()
            .change_context(errors::ApiErrorResponse::PaymentNotFound)?;
        let payment_intent = match payment_pre_fetched_info
            .filter(|info| info.payment_intent.payment_id == payment_id)
        {
            Some(info) => {
                helpers::validate_payment_profile(
                    profile_id_from_auth_layer,
                    info.payment_intent.profile_id.as_ref(),
                )?;
                info.payment_intent.clone()
            }
            None => helpers::find_payment_intent(
                state.store.as_ref(),
                &payment_id,
                &platform.get_processor().get_processor_merchant_id(),
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
                profile_id_from_auth_layer,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };

        helpers::validate_payment_status_against_not_allowed_statuses(
            payment_intent.status,
            &[
                storage_enums::IntentStatus::Cancelled,
                storage_enums::IntentStatus::Succeeded,
                storage_enums::IntentStatus::Processing,
                storage_enums::IntentStatus::RequiresCapture,
                storage_enums::IntentStatus::RequiresMerchantAction,
                storage_enums::IntentStatus::Review,
            ],
            "confirm",
        )?;

        let profile_id = payment_intent
            .profile_id
            .as_ref()
            .get_required_value("profile_id")
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("'profile_id' not set in payment intent")?;

        let mut payment_method_fetch_data = if feature_config.is_payment_method_modular_allowed {
            utils::when(
                req.off_session == Some(true) && req.recurring_details.is_none(),
                || {
                    Err(error_stack::report!(
                        errors::ApiErrorResponse::PreconditionFailed {
                            message: "off_session requires recurring_details".into(),
                        }
                    ))
                },
            )?;

            if let Some(payment_method_ref) = self.get_payment_method_reference(req) {
                let (payment_method_ref_to_use, token_data) = match req
                    .payment_token
                    .as_deref()
                    .filter(|payment_token| *payment_token == payment_method_ref)
                {
                    Some(payment_token) => {
                        // Best-effort: resolve the token to its stored payment_method_id. A
                        // self-hosted vault token minted by the modular PM service is not present in
                        // the legacy redis token store (different key), so a miss/error here is not
                        // fatal — fall back to using the reference as-is and let the modular fetch
                        // resolve it, instead of failing the payment with "token invalid or expired".
                        match helpers::retrieve_payment_token_data(
                            state,
                            payment_token.to_string(),
                            req.payment_method,
                        )
                        .await
                        {
                            Ok(
                                storage::PaymentTokenData::Permanent(card_token_data)
                                | storage::PaymentTokenData::PermanentCard(card_token_data),
                            ) => (
                                card_token_data
                                    .payment_method_id
                                    .as_deref()
                                    .unwrap_or(payment_method_ref)
                                    .to_owned(),
                                Some(storage::PaymentTokenData::PermanentCard(card_token_data)),
                            ),
                            Ok(storage::PaymentTokenData::WalletToken(data)) => (
                                data.payment_method_id.clone(),
                                Some(storage::PaymentTokenData::WalletToken(data)),
                            ),
                            Ok(
                                storage::PaymentTokenData::Temporary(..)
                                | storage::PaymentTokenData::TemporaryGeneric(..)
                                | storage::PaymentTokenData::AuthBankDebit(..)
                                | storage::PaymentTokenData::BankDebit(..)
                                | storage::PaymentTokenData::BankRedirect(..),
                            ) => (payment_method_ref.to_owned(), None),
                            Err(err) => {
                                logger::warn!(
                                    ?err,
                                    payment_method_ref,
                                    "Failed to fetch payment token from payment server; falling back to PM Modular Service"
                                );
                                (payment_method_ref.to_owned(), None)
                            }
                        }
                    }
                    None => (payment_method_ref.to_owned(), None),
                };

                logger::debug!(
                        "Organization is enabled for modular service, fetching payment method from PM Modular Service"
                    );
                let fetch_data = self
                    .fetch_payment_method_from_modular_service(
                        state,
                        req,
                        platform,
                        profile_id,
                        &payment_method_ref_to_use,
                    )
                    .await?;
                operations::PaymentMethodFetchData {
                    token_data,
                    ..fetch_data
                }
            } else {
                operations::PaymentMethodFetchData::default()
            }
        } else {
            let token_data = match (req.payment_token.clone(), req.payment_method) {
                (Some(token), Some(payment_method)) => Some(
                    helpers::retrieve_payment_token_data(state, token, Some(payment_method))
                        .await?,
                ),
                _ => None,
            };

            let payment_method_info = match token_data.as_ref() {
                Some(token_data) => {
                    helpers::retrieve_payment_method_from_db_with_token_data(
                        state,
                        platform.get_provider().get_key_store(),
                        token_data,
                        platform.get_processor().get_account().storage_scheme,
                    )
                    .await?
                }
                None => match req.recurring_details.as_ref() {
                    Some(RecurringDetails::PaymentMethodId(payment_method_id)) => Some(
                        state
                            .store
                            .find_payment_method(
                                platform.get_provider().get_key_store(),
                                payment_method_id,
                                platform.get_processor().get_account().storage_scheme,
                            )
                            .await
                            .to_not_found_response(
                                errors::ApiErrorResponse::PaymentMethodNotFound,
                            )?,
                    ),
                    _ => None,
                },
            };

            match payment_method_info {
                Some(payment_method)
                    if feature_config.should_use_modular_pm_path(
                        Some(payment_method.version),
                        payment_method.compatibility_updated_at,
                        Some(payment_method.last_modified),
                    ) =>
                {
                    logger::debug!(
                        "Payment method version is V2, fetching payment method from PM Modular Service"
                    );
                    let mut fetch_data = self
                        .fetch_payment_method_from_modular_service(
                            state,
                            req,
                            platform,
                            profile_id,
                            payment_method.get_id(),
                        )
                        .await?;
                    fetch_data.token_data = token_data;
                    fetch_data
                }
                Some(payment_method) => {
                    // Reached when the modular flag is off OR the payment method's timestamps
                    // favour the legacy copy — not only for non-eligible organizations.
                    logger::info!(
                        payment_method_id=%payment_method.get_id(),
                        payment_method_version=?payment_method.version,
                        compatibility_updated_at=?payment_method.compatibility_updated_at,
                        last_modified=?payment_method.last_modified,
                        "Legacy payment method path selected, skipping fetch from PM Modular Service."
                    );
                    operations::PaymentMethodFetchData::from_legacy(payment_method, token_data)
                }
                None => {
                    logger::debug!(
                        "No stored payment method resolved from the request; skipping payment method fetch."
                    );
                    operations::PaymentMethodFetchData {
                        payment_intent: None,
                        business_profile: None,
                        payment_method_info: None,
                        payment_method_with_raw_data: None,
                        token_data,
                    }
                }
            }
        };

        payment_method_fetch_data.payment_intent = Some(payment_intent);

        Ok(payment_method_fetch_data)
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
        PaymentConfirmOperation<'a, F>,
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
        utils::when(payment_method_data.is_none(), || {
            Err(errors::ApiErrorResponse::PaymentMethodNotFound)
        })?;

        Ok((op, payment_method_data, pm_id))
    }

    #[instrument(skip_all)]
    async fn add_task_to_process_tracker<'a>(
        &'a self,
        state: &'a SessionState,
        payment_attempt: &storage::PaymentAttempt,
        requeue: bool,
        schedule_time: Option<time::PrimitiveDateTime>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        // This spawns this futures in a background thread, the exception inside this future won't affect
        // the current thread and the lifecycle of spawn thread is not handled by runtime.
        // So when server shutdown won't wait for this thread's completion.
        let m_payment_attempt = payment_attempt.clone();
        let m_state = state.clone();
        let m_self = *self;
        tokio::spawn(
            async move {
                helpers::add_domain_task_to_pt(
                    &m_self,
                    &m_state,
                    &m_payment_attempt,
                    requeue,
                    schedule_time,
                )
                .await
            }
            .in_current_span(),
        );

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
    async fn populate_payment_data<'a>(
        &'a self,
        _state: &SessionState,
        payment_data: &mut PaymentData<F>,
        _processor: &domain::Processor,
        business_profile: &domain::Profile,
        connector_data: &api::ConnectorData,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        populate_installment_details(payment_data)?;
        payment_data.payment_attempt.request_extended_authorization = payment_data
            .payment_intent
            .get_request_extended_authorization_bool_if_connector_supports(
                connector_data.connector_name,
                business_profile.always_request_extended_authorization,
                payment_data.payment_attempt.payment_method,
                payment_data.payment_attempt.payment_method_type,
            );
        payment_data.payment_intent.enable_overcapture = payment_data
            .payment_intent
            .get_enable_overcapture_bool_if_connector_supports(
                connector_data.connector_name,
                business_profile.always_enable_overcapture,
                &payment_data.payment_attempt.capture_method,
            );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_external_three_ds_authentication_if_eligible<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        should_continue_confirm_transaction: &mut bool,
        connector_call_type: &ConnectorCallType,
        business_profile: &domain::Profile,
        processor: &domain::Processor,
        initiator: Option<&domain::Initiator>,
        mandate_type: Option<MandateTransactionType>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        let external_authentication_flow =
            helpers::get_payment_external_authentication_flow_during_confirm(
                state,
                processor,
                business_profile,
                payment_data,
                connector_call_type,
                mandate_type,
            )
            .await?;
        payment_data.authentication = match external_authentication_flow {
            Some(helpers::PaymentExternalAuthenticationFlow::PreAuthenticationFlow {
                acquirer_details,
                card,
                token,
            }) => {
                let billing_address = payment_data.address.get_payment_method_billing().cloned();
                let shipping = payment_data.address.get_shipping().cloned();
                let browser_info: Option<
                    hyperswitch_domain_models::router_request_types::BrowserInformation,
                > = payment_data
                    .payment_attempt
                    .browser_info
                    .clone()
                    .parse_value("BrowserInfo")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to parse browser_info")?;
                let authentication_store = Box::pin(authentication::perform_pre_authentication(
                    state,
                    processor,
                    payment_data.payment_attempt.merchant_id.clone(),
                    *card,
                    token,
                    business_profile,
                    acquirer_details,
                    payment_data.payment_attempt.payment_id.clone(),
                    payment_data.payment_attempt.organization_id.clone(),
                    payment_data.payment_intent.force_3ds_challenge,
                    payment_data.payment_intent.psd2_sca_exemption_type,
                    billing_address,
                    shipping,
                    browser_info,
                    initiator,
                    Some(payment_data.payment_intent.amount),
                    payment_data.payment_intent.currency,
                ))
                .await?;
                if authentication_store
                    .authentication
                    .is_separate_authn_required()
                    || authentication_store
                        .authentication
                        .authentication_status
                        .is_failed()
                {
                    *should_continue_confirm_transaction = false;
                    // raise error if authentication_connector is not present since it should be present in the current flow
                    let authentication_connector = authentication_store
                        .authentication
                        .authentication_connector
                        .clone()
                        .ok_or(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable(
                            "authentication_connector not present in authentication record",
                        )?;
                    let connector = authentication_connector
                        .parse::<common_enums::connector_enums::Connector>()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Invalid authentication connector name")?;
                    let dimensions = dimension_state::Dimensions::new()
                        .with_processor_merchant_id(processor.get_processor_merchant_id())
                        .with_connector(connector);
                    let poll_config = dimensions
                        .get_poll_config_external_three_ds(
                            state.store.as_ref(),
                            state.superposition_service.as_ref(),
                            Some(payment_data.payment_intent.get_id()),
                        )
                        .await;
                    payment_data.poll_config = Some(poll_config)
                }
                Some(authentication_store)
            }
            Some(helpers::PaymentExternalAuthenticationFlow::PostAuthenticationFlow {
                authentication_id,
            }) => {
                let authentication_store = Box::pin(authentication::perform_post_authentication(
                    state,
                    processor,
                    business_profile.clone(),
                    authentication_id.clone(),
                    &payment_data.payment_intent.payment_id,
                ))
                .await?;
                //If authentication is not successful, skip the payment connector flows and mark the payment as failure
                if authentication_store.authentication.authentication_status
                    != api_models::enums::AuthenticationStatus::Success
                {
                    *should_continue_confirm_transaction = false;
                }
                Some(authentication_store)
            }
            None => None,
        };
        Ok(())
    }

    async fn apply_three_ds_authentication_strategy<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        business_profile: &domain::Profile,
    ) {
        metrics::THREE_DS_EXEMPTION_INCOMING_REQUESTS.add(
            1,
            router_env::metric_attributes!(("merchant_id", business_profile.merchant_id.clone()),),
        );
        // If the business profile has a three_ds_decision_rule_algorithm, we will use it to determine the 3DS strategy (authentication_type, exemption_type and force_three_ds_challenge)
        if let Some(algorithm_id) = business_profile.get_three_ds_decision_rule_algorithm_id() {
            metrics::THREE_DS_EXEMPTION_ALGORITHM_FOUND.add(
                1,
                router_env::metric_attributes!((
                    "merchant_id",
                    business_profile.merchant_id.clone()
                ),),
            );
            logger::info!(
                "Three DS Decision Rule Algorithm Id {}",
                algorithm_id.get_string_repr()
            );
            // get additional card info from payment data
            let additional_card_info = payment_data
                .payment_attempt
                .payment_method_data
                .as_ref()
                .map(|payment_method_data| {
                    payment_method_data
                        .clone()
                        .parse_value::<api_models::payments::AdditionalPaymentData>(
                            "additional_payment_method_data",
                        )
                })
                .transpose()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("unable to parse value into additional_payment_method_data")
                .inspect_err(|err| {
                    logger::error!(
                        "Error while parsing additional_payment_method_data {:?}",
                        err
                    )
                })
                .ok()
                .flatten()
                .and_then(|additional_payment_method_data| {
                    additional_payment_method_data.get_additional_card_info()
                });
            // get acquirer details from business profile based on card network
            let acquirer_config = additional_card_info.as_ref().and_then(|card_info| {
                card_info
                    .card_network
                    .clone()
                    .and_then(|network| business_profile.get_acquirer_details_from_network(network))
            });
            let acquirer_country = business_profile
                .merchant_country_code
                .as_ref()
                .map(|country_code| {
                    country_code.validate_and_get_country_from_merchant_country_code()
                })
                .transpose()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error while parsing country from merchant country code")
                .inspect_err(|err| {
                    logger::error!(
                        "Error while parsing country from merchant country code {:?}",
                        err
                    )
                })
                .ok()
                .flatten();
            // Compute card_discovery and set it on payment_attempt BEFORE the 3DS rule evaluation
            payment_data.payment_attempt.card_discovery =
                payment_data.get_card_discovery_for_card_payment_method();
            // get three_ds_decision_rule_output using algorithm_id and payment data
            let decision = three_ds_decision_rule::get_three_ds_decision_rule_output(
                state,
                &business_profile.merchant_id,
                api_models::three_ds_decision_rule::ThreeDsDecisionRuleExecuteRequest {
                    routing_id: algorithm_id,
                    payment: api_models::three_ds_decision_rule::PaymentData {
                        amount: payment_data.payment_intent.amount,
                        currency: payment_data
                            .payment_intent
                            .currency
                            .ok_or(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("currency is not set in payment intent")
                            .inspect_err(|err| logger::error!("{:?}", err))
                            .ok()
                            .unwrap_or_default(),
                        card_bin: payment_data
                            .payment_method_data
                            .as_ref()
                            .and_then(|payment_method_data| payment_method_data.get_card_iin())
                            .or_else(|| {
                                additional_card_info
                                    .as_ref()
                                    .and_then(|card_info| card_info.card_isin.clone())
                            }),
                        extended_card_bin: payment_data
                            .payment_method_data
                            .as_ref()
                            .and_then(|payment_method_data| {
                                payment_method_data.get_card_extended_bin()
                            })
                            .or_else(|| {
                                additional_card_info
                                    .as_ref()
                                    .and_then(|card_info| card_info.card_extended_bin.clone())
                            }),
                        business_country: payment_data
                            .payment_intent
                            .business_country
                            .map(common_enums::Country::from_alpha2),
                    },
                    payment_method: Some(
                        api_models::three_ds_decision_rule::PaymentMethodMetaData {
                            card_network: additional_card_info
                                .as_ref()
                                .and_then(|info| info.card_network.clone()),
                            card_discovery: payment_data.payment_attempt.card_discovery,
                        },
                    ),
                    issuer: Some(api_models::three_ds_decision_rule::IssuerData {
                        name: additional_card_info
                            .as_ref()
                            .and_then(|info| info.card_issuer.clone()),
                        country: additional_card_info
                            .as_ref()
                            .map(|info| {
                                info.card_issuing_country_code
                                    .clone()
                                    .parse_enum("CountryAlpha2")
                            })
                            .transpose()
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable(
                                "Error while getting country enum from issuer country code",
                            )
                            .inspect_err(|err| {
                                logger::error!(
                                    "Error while getting country enum from issuer country {:?}",
                                    err
                                )
                            })
                            .ok()
                            .flatten()
                            .map(common_enums::Country::from_alpha2),
                    }),
                    customer_device: None,
                    acquirer: acquirer_config.as_ref().map(|acquirer| {
                        api_models::three_ds_decision_rule::AcquirerData {
                            country: acquirer_country,
                            fraud_rate: acquirer.acquirer_fraud_rate,
                        }
                    }),
                    metadata: payment_data
                        .payment_intent
                        .metadata
                        .clone()
                        .map(untrusted_input::UntrustedJson::from_stored),
                },
            )
            .await
            .inspect_err(|err| {
                logger::error!(
                    "Error while getting three_ds_decision_rule output {:?}",
                    err
                )
            })
            .ok()
            .unwrap_or_default();
            metrics::THREE_DS_EXEMPTION_DECISION_COMPUTED.add(
                1,
                router_env::metric_attributes!((
                    "merchant_id",
                    business_profile.merchant_id.clone()
                ),),
            );
            logger::info!("Three DS Decision Rule Output: {:?}", decision);
            // We should update authentication_type from the Three DS Decision if it is not already set
            if payment_data.payment_attempt.authentication_type.is_none() {
                payment_data.payment_attempt.authentication_type =
                    Some(common_enums::AuthenticationType::foreign_from(decision));
            }
            // We should update psd2_sca_exemption_type from the Three DS Decision
            payment_data.payment_intent.psd2_sca_exemption_type = decision.foreign_into();
            // We should update force_3ds_challenge from the Three DS Decision
            payment_data.payment_intent.force_3ds_challenge =
                decision.should_force_3ds_challenge().then_some(true);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_unified_authentication_service_if_eligible<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        should_continue_confirm_transaction: &mut bool,
        connector_call_type: &ConnectorCallType,
        business_profile: &domain::Profile,
        platform: &domain::Platform,
        mandate_type: Option<MandateTransactionType>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        let unified_authentication_service_flow =
            helpers::decide_action_for_unified_authentication_service(
                state,
                platform.get_processor(),
                business_profile,
                payment_data,
                connector_call_type,
                mandate_type,
            )
            .await?;

        if let Some(unified_authentication_service_flow) = unified_authentication_service_flow {
            match unified_authentication_service_flow {
                helpers::UnifiedAuthenticationServiceFlow::ClickToPayInitiate => {
                    let authentication_product_ids = business_profile
                    .authentication_product_ids
                    .clone()
                    .ok_or(errors::ApiErrorResponse::PreconditionFailed {
                        message: "authentication_product_ids is not configured in business profile"
                            .to_string(),
                    })?;
                    let click_to_pay_mca_id = authentication_product_ids
                    .get_click_to_pay_connector_account_id()
                    .change_context(errors::ApiErrorResponse::MissingRequiredField {
                        field_name: "authentication_product_ids".into(),
                    })?;
                    let merchant_id = &business_profile.merchant_id;
                    let connector_mca = state.accounts_store.find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                                merchant_id,
                                &click_to_pay_mca_id,
                                platform.get_processor().get_key_store(),
                            )
                        .await
                        .to_not_found_response(
                            errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                                id: click_to_pay_mca_id.get_string_repr().to_string(),
                            },
                        )?;
                        let authentication_id =
                            common_utils::id_type::AuthenticationId::generate_authentication_id(consts::AUTHENTICATION_ID_PREFIX);
                        let payment_method = payment_data.payment_attempt.payment_method.ok_or(
                            errors::ApiErrorResponse::MissingRequiredField {
                                field_name: "payment_method".into(),
                            },
                        )?;

                        let merchant_details = Some(unified_authentication_service::MerchantDetails {
                            merchant_id: Some(business_profile.merchant_id.get_string_repr().to_string()),
                            merchant_name: None,
                            merchant_category_code: business_profile.merchant_category_code.clone(),
                            merchant_country_code: business_profile.merchant_country_code.clone(),
                            endpoint_prefix: None,
                            three_ds_requestor_url: None,
                            three_ds_requestor_id: None,
                            three_ds_requestor_name: None,
                            notification_url: None,
                            webhook_url: None,
                        });

                        ClickToPay::pre_authentication(
                            state,
                            &payment_data.payment_attempt.merchant_id,
                            Some(&payment_data.payment_intent.payment_id),
                            payment_data.payment_method_data.as_ref(),
                            payment_data.payment_attempt.payment_method_type,
                            &helpers::MerchantConnectorAccountType::DbVal(Box::new(connector_mca.clone())),
                            &connector_mca.connector_name,
                            &authentication_id,
                            payment_method,
                            payment_data.payment_intent.amount,
                            payment_data.payment_intent.currency,
                            payment_data.service_details.clone(),
                            merchant_details.as_ref(),
                            None,
                            None,
                            None,
                            None,
                            None,
                        )
                        .await?;

                        payment_data.payment_attempt.authentication_id = Some(authentication_id.clone());
                        let response = ClickToPay::post_authentication(
                            state,
                            business_profile,
                            Some(&payment_data.payment_intent.payment_id),
                            &helpers::MerchantConnectorAccountType::DbVal(Box::new(connector_mca.clone())),
                            &connector_mca.connector_name,
                            &authentication_id,
                            payment_method,
                            &payment_data.payment_intent.merchant_id,
                            None,
                            None
                        )
                        .await?;
                        let (network_token, authentication_status) = match response.response.clone() {
                            Ok(unified_authentication_service::UasAuthenticationResponseData::PostAuthentication {
                                authentication_details,
                            }) => {
                                let token_details = authentication_details.token_details.ok_or(errors::ApiErrorResponse::InternalServerError)
                                    .attach_printable("Missing authentication_details.token_details")?;
                                (Some(
                                    hyperswitch_domain_models::payment_method_data::NetworkTokenData {
                                        token_number: token_details.payment_token,
                                        token_exp_month: token_details
                                            .token_expiration_month,
                                        token_exp_year: token_details
                                            .token_expiration_year,
                                        token_cryptogram: authentication_details
                                            .dynamic_data_details
                                            .and_then(|data| data.dynamic_data_value),
                                        card_issuer: None,
                                        card_network: None,
                                        card_type: None,
                                        card_issuing_country: None,
                                        bank_code: None,
                                        // The Click to Pay post-authentication response
                                        // (`token_details`) carries no card holder name, only the
                                        // token, expiry, cryptogram and ECI.
                                        card_holder_name: None,
                                        nick_name: None,
                                        eci: authentication_details.eci,
                                        par: None,
                                    }),common_enums::AuthenticationStatus::Success)
                            },

                            Ok(unified_authentication_service::UasAuthenticationResponseData::PreAuthentication { .. })
                            | Ok(unified_authentication_service::UasAuthenticationResponseData::Confirmation {})
                            | Ok(unified_authentication_service::UasAuthenticationResponseData::Authentication { .. })
                            | Ok(unified_authentication_service::UasAuthenticationResponseData::Webhook { .. })=> Err(errors::ApiErrorResponse::InternalServerError).attach_printable("unexpected response received from unified authentication service")?,
                            Err(_) => (None, common_enums::AuthenticationStatus::Failed)
                        };
                        payment_data.payment_attempt.payment_method =
                            Some(common_enums::PaymentMethod::Card);

                        payment_data.payment_method_data = network_token
                            .clone()
                            .map(domain::PaymentMethodData::NetworkToken);

                        let authentication = uas_utils::create_new_authentication(
                            state,
                            payment_data.payment_attempt.merchant_id.clone(),
                            Some(connector_mca.connector_name.to_string()),
                            business_profile.get_id().clone(),
                            Some(payment_data.payment_intent.get_id().clone()),
                            Some(click_to_pay_mca_id.to_owned()),
                            &authentication_id,
                            payment_data.service_details.clone(),
                            authentication_status,
                            network_token.clone(),
                            payment_data.payment_attempt.organization_id.clone(),
                            payment_data.payment_intent.force_3ds_challenge,
                            payment_data.payment_intent.psd2_sca_exemption_type,
                            None,
                            None,
                            None,
                            None,
                            None,
                            None,
                            None,
                            None,
                            platform.get_processor(),
                            platform.get_initiator(),
                        )
                        .await?;
                        let authentication_store = hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore {
                            cavv: network_token.and_then(|token| token.token_cryptogram),
                            authentication
                        };
                        payment_data.authentication = Some(authentication_store);
                },
                helpers::UnifiedAuthenticationServiceFlow::ExternalAuthenticationInitiate {
                    acquirer_details,
                    ..
                } => {
                    let (authentication_connector, _three_ds_connector_account) =
                    authentication::utils::get_authentication_connector_data(state, platform.get_processor(), business_profile, None).await?;


            let return_url = PaymentCallbackRoute::authorize_url(
                &state.base_url,
                state.payment_callback_config().await?.mode,
                &ConnectorCallbackPath {
                    payment_id: payment_data.payment_attempt.payment_id.clone(),
                    merchant_id: payment_data.payment_attempt.processor_merchant_id.clone(),
                    connector: payment_data.payment_attempt.connector.as_ref()
                        .get_required_value("connector")?.to_string(),
                },
            ).persist(state).await?;

            let domain_address  = payment_data.address.get_payment_method_billing().map(|address| address.clone().foreign_into());
            let shipping = payment_data.address.get_shipping().map(|address| address.clone().foreign_into());
            let browser_info: Option<api_models::payments::BrowserInformation> = payment_data.payment_attempt.browser_info
                .clone()
                .parse_value("BrowserInfo")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to parse browser_info")?;

            let customer_data = payment_data.payment_intent.customer_details
                .clone()
                .map(|customer_details_encrypted| {
                    customer_details_encrypted
                        .into_inner()
                        .expose()
                        .parse_value::<hyperswitch_domain_models::payments::payment_intent::CustomerData>("CustomerData")
                })
                .transpose()
                .change_context(errors::StorageError::DeserializationFailed)
                .attach_printable("Failed to parse customer data from payment intent")
                .change_context(errors::ApiErrorResponse::InternalServerError)?;

            let email = customer_data.as_ref().and_then(|cust| cust.email.clone());

            let customer_details = customer_data.map(|cust| api_models::payments::CustomerDetails {
                id: payment_data.payment_intent.customer_id.clone(),
                name: cust.name,
                email: cust.email,
                phone: cust.phone,
                phone_country_code: cust.phone_country_code,
                tax_registration_id: cust.tax_registration_id,
                document_details: cust.customer_document_details,
                date_of_birth: cust.date_of_birth,
            });

            let authentication_acquirer_details = api_models::authentication::AcquirerDetails {
                merchant_country_code: acquirer_details.as_ref().and_then(|details| details.acquirer_country_code.clone()),
                acquirer_bin: acquirer_details.as_ref().map(|details| details.acquirer_bin.clone()),
                acquirer_merchant_id: acquirer_details.as_ref().map(|details| details.acquirer_merchant_id.clone())
            };

            let (authentication_create_response, eligibility_response) = {
                let auth_config = &state.conf.micro_services.authentication_service;
                let currency = payment_data.payment_intent.currency.ok_or(errors::ApiErrorResponse::MissingRequiredField {
                    field_name: "currency".into(),
                }).attach_printable("Currency missing")?;

                let auth_req = api_models::authentication::AuthenticationCreateRequest {
                        authentication_id: None,
                        profile_id: None,
                        amount: payment_data.payment_intent.amount,
                        authentication_connector: Some(authentication_connector),
                        currency,
                        return_url: Some(return_url),
                        force_3ds_challenge: payment_data.payment_intent.force_3ds_challenge,
                        psd2_sca_exemption_type: payment_data.payment_intent.psd2_sca_exemption_type,
                        profile_acquirer_id: None,
                        acquirer_details: Some(authentication_acquirer_details),
                        customer_details,
                    };

                let pm_data: api_models::payments::PaymentMethodData = match payment_data.payment_method_data.clone() {
                    Some(hyperswitch_domain_models::payment_method_data::PaymentMethodData::Card(card)) => {
                        api_models::payments::PaymentMethodData::Card(
                            api_models::payments::Card {
                                card_number: card.card_number,
                                card_exp_month: card.card_exp_month,
                                card_exp_year: card.card_exp_year,
                                card_holder_name: card.card_holder_name,
                                card_cvc: card.card_cvc,
                                card_issuer: card.card_issuer,
                                card_network: card.card_network,
                                card_type: card.card_type,
                                card_subtype: card.card_subtype,
                                card_segment_type: card.card_segment_type,
                                funding_source: card.funding_source,
                                card_issuing_country: card.card_issuing_country,
                                card_issuing_country_code: card.card_issuing_country_code,
                                bank_code: card.bank_code,
                                nick_name: card.nick_name,
                            }
                        )
                    },
                    Some(_) => {
                        Err(errors::ApiErrorResponse::NotSupported {
                            message: "Payment method not supported for modular authentication".to_string(),
                        })
                        .attach_printable("Unsupported payment method for modular authentication")?
                    }
                    None => {
                        Err(errors::ApiErrorResponse::MissingRequiredField {
                            field_name: "payment_method_data".into(),
                        })
                        .attach_printable("payment_method_data missing in payment_data")?
                    }
                };

                let eligibility_req = api_models::authentication::AuthenticationEligibilityRequest {
                    payment_method_data: pm_data,
                    payment_method: payment_data
                        .payment_attempt
                        .payment_method
                        .ok_or(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("payment_method not found in payment_attempt")?,
                    payment_method_type: payment_data.payment_attempt.payment_method_type,
                    client_secret: None,
                    profile_id: None,
                    billing: domain_address,
                    shipping,
                    browser_information: browser_info.clone(),
                    email: email.clone(),
                    merchant_name: auth_config.as_ref().map(|_| business_profile.profile_name.clone()),
                };

                // If micro service is enabled we do api call else do internal function call
                if let Some(auth_config) = auth_config {
                    let req_identifier = router_env::RequestIdentifier::new("x-request-id");
                    let client = crate::core::authentication_client::AuthenticationServiceClient::new(
                        auth_config,
                        &req_identifier,
                    ).change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to create auth client")?;

                    let auth_create_resp = crate::core::authentication_client::AuthenticationCreateFlow::call(
                        state,
                        &client,
                        auth_req,
                    ).await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to call authentication create flow")?;

                    payment_data.payment_attempt.authentication_id = Some(auth_create_resp.authentication_id.clone());

                    let elig_resp = crate::core::authentication_client::AuthenticationEligibilityFlow::call(
                        state,
                        &client,
                        (
                            eligibility_req,
                            auth_create_resp.authentication_id.get_string_repr().to_owned(),
                        ),
                    ).await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to call authentication eligibility flow")?;

                    (auth_create_resp, elig_resp)
                } else {
                    let auth_create_resp = crate::core::unified_authentication_service::authentication_create_core(
                        state.clone(),
                        platform.clone(),
                        Some(business_profile.get_id().clone()),
                        auth_req
                    ).await?
                    .get_json_body()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to get json body from authentication create response")?;

                    payment_data.payment_attempt.authentication_id = Some(auth_create_resp.authentication_id.clone());

                    let elig_resp = Box::pin(crate::core::unified_authentication_service::authentication_eligibility_core(
                        state.clone(),
                        platform.clone(),
                        Some(business_profile.get_id().clone()),
                        eligibility_req,
                        auth_create_resp.authentication_id.clone(),
                    )).await?
                    .get_json_body()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to get json body from authentication eligibility response")?;

                    (auth_create_resp, elig_resp)
                }
            };

                if eligibility_response.is_separate_authn_required()
                    || eligibility_response.status.is_failed()
                {
                    *should_continue_confirm_transaction = false;
                    // raise error if authentication_connector is not present since it should be present in the current flow
                    let authentication_connector = authentication_create_response.authentication_connector
                        .ok_or(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("authentication_connector not found in eligibility_response")?;
                    let connector = authentication_connector
                        .to_string()
                        .parse::<common_enums::connector_enums::Connector>()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Invalid authentication connector name")?;
                    let dimensions = dimension_state::Dimensions::new()
                        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
                        .with_connector(connector);
                    let poll_config = dimensions
                        .get_poll_config_external_three_ds(
                            state.store.as_ref(),
                            state.superposition_service.as_ref(),
                            Some(payment_data.payment_intent.get_id()),
                        )
                        .await;
                    payment_data.poll_config = Some(poll_config)
                }

                 let three_ds_data = eligibility_response.eligibility_response_params.as_ref().map(|param| {
                    match param {
                        api_models::authentication::EligibilityResponseParams::ThreeDsData(data) => data.clone(),
                    }
                });

                 let authentication_domain_model = authentication::transformers::construct_authentication_domain_model(
                    (
                        authentication_create_response.clone(),
                        eligibility_response.clone(),
                        three_ds_data.clone(),
                        payment_data.payment_attempt.profile_id.clone(),
                        payment_data.payment_attempt.organization_id.clone(),
                    )
                 )
                    .update_storage_scheme(platform.get_processor().get_account().storage_scheme);

                let authentication_store = hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore {
                        cavv: None,
                    authentication:authentication_domain_model
                    };

                    payment_data.authentication = Some(authentication_store.clone());

                },
                helpers::UnifiedAuthenticationServiceFlow::ExternalAuthenticationPostAuthenticate {authentication_id} => {
                    let (_authentication_connector, three_ds_connector_account) =
                    authentication::utils::get_authentication_connector_data(state, platform.get_processor(), business_profile, None).await?;
                let is_pull_mechanism_enabled =
                    utils::check_if_pull_mechanism_for_external_3ds_enabled_from_connector_metadata(
                        three_ds_connector_account
                            .get_metadata()
                            .map(|metadata| metadata.expose()),
                    );

                let sync_response = if !payment_data.payment_attempt.status.is_terminal_status() && is_pull_mechanism_enabled {
                    let sync_req = api_models::authentication::AuthenticationSyncRequest {
                        client_secret: None,
                        payment_method_details: None,
                        authentication_id: authentication_id.clone(),
                    };

                    // If micro service is enabled we do api call else do internal function call
                    if let Some(auth_config) = &state.conf.micro_services.authentication_service {
                        let req_identifier = router_env::RequestIdentifier::new("x-request-id");
                        let client = crate::core::authentication_client::AuthenticationServiceClient::new(
                            auth_config,
                            &req_identifier,
                        )
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to create auth client")?;

                        let merchant_id = if auth_config.merchant_name.is_empty() {
                            business_profile.merchant_id.get_string_repr().to_owned()
                        } else {
                            auth_config.merchant_name.clone()
                        };

                        crate::core::authentication_client::AuthenticationSyncFlow::call(
                            state,
                            &client,
                            (sync_req, merchant_id),
                        ).await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to call authentication sync flow")?
                    } else {
                        let resp = Box::pin(crate::core::unified_authentication_service::authentication_sync_core(
                            state.clone(),
                            platform.clone(),
                            Some(business_profile.get_id().clone()),
                            services::api::AuthFlow::Merchant,
                            sync_req,
                        ))
                        .await?
                        .get_json_body()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to get json body from authentication sync response")?;
                    router_env::logger::info!("Authentication Microservice Sync Response is : {:#?}", resp);
                    resp
                }
            } else {
                return Err(errors::ApiErrorResponse::InternalServerError).attach_printable("Pull mechanism disabled or terminal status during post-authentication sync")?;
            };

            let updated_authentication_status = sync_response.status;

                 let authentication_domain_model = authentication::transformers::construct_authentication_domain_model(
                    (
                        sync_response.clone(),
                        payment_data.payment_attempt.organization_id.clone(),
                    )
                 )
                    .update_storage_scheme(platform.get_processor().get_account().storage_scheme);

                let cavv = if updated_authentication_status
                    == api_models::enums::AuthenticationStatus::Success
                {
                    let cryptogram = sync_response
                        .authentication_details
                        .and_then(|authentication_details| authentication_details.three_ds_data)
                        .and_then(|data| data.authentication_cryptogram)
                        .ok_or(errors::ApiErrorResponse::MissingRequiredField {
                            field_name: "authentication_cryptogram".into(),
                        })?;

                    match cryptogram {
                        api_models::authentication::Cryptogram::Cavv {
                            authentication_cryptogram,
                        } => Some(authentication_cryptogram),
                    }
                } else {
                    None
                };

                let authentication_store =
                        hyperswitch_domain_models::router_request_types::authentication::AuthenticationStore {
                            cavv,
                            authentication:authentication_domain_model
                        };

                payment_data.authentication = Some(authentication_store);
                //If authentication is not successful, skip the payment connector flows and mark the payment as failure
                if updated_authentication_status != api_models::enums::AuthenticationStatus::Success
                {
                    *should_continue_confirm_transaction = false;
                }
            },
                }
        }

        Ok(())
    }

    #[instrument(skip_all)]
    async fn guard_payment_against_blocklist<'a>(
        &'a self,
        state: &SessionState,
        processor: &domain::Processor,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        payment_data: &mut PaymentData<F>,
        business_profile: &domain::Profile,
    ) -> CustomResult<bool, errors::ApiErrorResponse> {
        blocklist_utils::validate_data_for_blocklist(
            state,
            processor,
            dimensions,
            payment_data,
            business_profile,
        )
        .await
    }

    #[instrument(skip_all)]
    async fn populate_payment_fingerprint<'a>(
        &'a self,
        state: &SessionState,
        processor: &domain::Processor,
        payment_data: &mut PaymentData<F>,
    ) {
        blocklist_utils::populate_payment_fingerprint(state, processor.get_account(), payment_data)
            .await
    }

    #[instrument(skip_all)]
    async fn store_extended_card_info_temporarily<'a>(
        &'a self,
        state: &SessionState,
        payment_id: &common_utils::id_type::PaymentId,
        business_profile: &domain::Profile,
        payment_method_data: Option<&domain::PaymentMethodData>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        if let (Some(true), Some(domain::PaymentMethodData::Card(card)), Some(merchant_config)) = (
            business_profile.is_extended_card_info_enabled,
            payment_method_data,
            business_profile.extended_card_info_config.clone(),
        ) {
            let merchant_config = merchant_config
                    .expose()
                    .parse_value::<ExtendedCardInfoConfig>("ExtendedCardInfoConfig")
                    .map_err(|err| logger::error!(parse_err=?err,"Error while parsing ExtendedCardInfoConfig"));

            let card_data = ExtendedCardInfo::from(card.clone())
                    .encode_to_vec()
                    .map_err(|err| logger::error!(encode_err=?err,"Error while encoding ExtendedCardInfo to vec"));

            let (Ok(merchant_config), Ok(card_data)) = (merchant_config, card_data) else {
                return Ok(());
            };

            let encrypted_payload =
                    services::encrypt_jwe(&card_data, merchant_config.public_key.peek(), services::EncryptionAlgorithm::A256GCM, None)
                        .await
                        .map_err(|err| {
                            logger::error!(jwe_encryption_err=?err,"Error while JWE encrypting extended card info")
                        });

            let Ok(encrypted_payload) = encrypted_payload else {
                return Ok(());
            };

            let redis_conn = state
                .store
                .get_redis_conn()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to get redis connection")?;

            let key = helpers::get_redis_key_for_extended_card_info(
                &business_profile.merchant_id,
                payment_id,
            );

            redis_conn
                .set_key_with_expiry(
                    &key.into(),
                    encrypted_payload.clone(),
                    (*merchant_config.ttl_in_secs).into(),
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to add extended card info in redis")?;

            logger::info!("Extended card info added to redis");
        }

        Ok(())
    }
}

impl PaymentConfirm {
    async fn resolve_legacy_token_payment_method_context(
        self,
        state: &SessionState,
        platform: &domain::Platform,
        prefetched_token_data: Option<storage::PaymentTokenData>,
        payment_method_info: Option<domain::PaymentMethod>,
        token: Option<String>,
        payment_method: Option<common_enums::enums::PaymentMethod>,
    ) -> RouterResult<(
        Option<storage::PaymentTokenData>,
        Option<domain::PaymentMethod>,
    )> {
        // Case - payment_token was sent in the request
        // token_data was fetched from redis
        // payment_method was fetched from DB
        if prefetched_token_data.is_some() && payment_method_info.is_some() {
            Ok((prefetched_token_data, payment_method_info))
        // Case - payment_token was sent in the request but token_data or payment_method could not be fetched
        } else if let Some(token) = token {
            let token_data =
                helpers::retrieve_payment_token_data(state, token, payment_method).await?;

            let payment_method_info = helpers::retrieve_payment_method_from_db_with_token_data(
                state,
                platform.get_provider().get_key_store(),
                &token_data,
                platform.get_processor().get_account().storage_scheme,
            )
            .await?
            .or(payment_method_info);

            Ok((Some(token_data), payment_method_info))
        // Case - payment_token was not sent in the request
        } else {
            Ok((None, payment_method_info))
        }
    }

    async fn fetch_payment_method_from_modular_service(
        &self,
        state: &SessionState,
        req: &api::PaymentsRequest,
        platform: &domain::Platform,
        profile_id: &common_utils::id_type::ProfileId,
        payment_method_ref: &str,
    ) -> RouterResult<operations::PaymentMethodFetchData> {
        let pmd = req
            .payment_method_data
            .clone()
            .and_then(|pmd| pmd.payment_method_data)
            .map(Into::into);
        let mut card_token_data = match pmd {
            Some(domain::PaymentMethodData::CardToken(token)) => Some(token),
            _ => None,
        };
        // Self-hosted (default) vault repeat-customer flow: the saved card is referenced by the
        // top-level `payment_token`, while the freshly-tokenized CVC arrives as `card_cvc_token`
        // (minted by the modular PM service and stored in redis keyed by that token). Resolve it to
        // the raw CVC here so the modular fetch below receives a usable card. `take()` consumes the
        // token so it is not carried any further.
        if let Some(token) = card_token_data.as_mut() {
            if let Some(card_cvc_token) = token.card_cvc_token.take() {
                utils::when(
                    req.retry_action == Some(api_models::enums::RetryAction::ManualRetry),
                    || {
                        Err(errors::ApiErrorResponse::PreconditionFailed {
                            message: "Manual retry is not supported with card_cvc_token"
                                .to_string(),
                        })
                    },
                )?;
                let resolved_cvc = vault::retrieve_cvc_from_payment_token(
                    state,
                    card_cvc_token.peek(),
                    platform.get_provider().get_key_store(),
                    vault::CvcReadMode::ReadAndDelete,
                )
                .await?;
                token.card_cvc = Some(resolved_cvc);
            }
        }
        if let Some(card_cvc) = req.card_cvc.clone() {
            if let Some(card_token_data) = card_token_data.as_mut() {
                card_token_data.card_cvc = Some(card_cvc);
            } else {
                card_token_data = Some(domain::CardToken {
                    card_holder_name: None,
                    card_cvc: Some(card_cvc),
                    card_cvc_token: None,
                });
            }
        }

        let pm_info = pm_transformers::fetch_payment_method_from_modular_service(
            state,
            platform,
            profile_id,
            payment_method_ref,
            card_token_data,
            true, // fetch raw card detail from the internal vault
            helpers::is_off_session_mit_for_payment_method(req, payment_method_ref),
        )
        .await?;
        logger::info!("Payment method fetched from PM Modular Service.");

        // The customer id in the request can be the `merchant_reference_id` of the customer, while
        // the payment method holds the id of the customer record.
        let request_customer_id = match req.get_customer_id() {
            Some(customer_id) => Some(
                helpers::resolve_request_customer_id(state, platform.get_provider(), customer_id)
                    .await,
            ),
            None => None,
        };

        utils::when(
            request_customer_id.as_ref().is_some_and(|customer_id| {
                pm_info.payment_method.customer_id.as_ref() != Some(customer_id)
            }),
            || {
                logger::info!(
                    "Payment method id does not belong to the customer id provided in the request."
                );
                Err(errors::ApiErrorResponse::PaymentMethodNotFound)
            },
        )?;

        Ok(operations::PaymentMethodFetchData::from_modular(pm_info))
    }

    fn get_payment_method_reference(self, req: &api::PaymentsRequest) -> Option<&str> {
        req.payment_token
            .as_deref()
            .or(match req.recurring_details.as_ref() {
                Some(RecurringDetails::PaymentMethodId(payment_method_id)) => {
                    Some(payment_method_id.as_str())
                }
                _ => None,
            })
    }
}

#[cfg(feature = "v2")]
#[async_trait]
impl<F: Clone + Sync> UpdateTracker<F, PaymentData<F>, api::PaymentsRequest> for PaymentConfirm {
    #[instrument(skip_all)]
    async fn update_trackers<'b>(
        &'b self,
        _state: &'b SessionState,
        _req_state: ReqState,
        _processor: &domain::Processor,
        mut _payment_data: PaymentData<F>,
        _customer: Option<domain::Customer>,
        _frm_suggestion: Option<FrmSuggestion>,
        _header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        _dimensions: &dimension_state::DimensionWithProcessorAndProviderMerchaantId,
    ) -> RouterResult<(
        BoxedOperation<'b, F, api::PaymentsRequest, PaymentData<F>>,
        PaymentData<F>,
    )>
    where
        F: 'b + Send,
    {
        todo!()
    }
}

#[cfg(feature = "v1")]
#[async_trait]
impl<F: Clone + Sync> UpdateTracker<F, PaymentData<F>, api::PaymentsRequest> for PaymentConfirm {
    #[instrument(skip_all)]
    async fn update_trackers<'b>(
        &'b self,
        state: &'b SessionState,
        req_state: ReqState,
        processor: &domain::Processor,
        mut payment_data: PaymentData<F>,
        frm_suggestion: Option<FrmSuggestion>,
        header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<(
        BoxedOperation<'b, F, api::PaymentsRequest, PaymentData<F>>,
        PaymentData<F>,
    )>
    where
        F: 'b + Send,
    {
        let storage_scheme = processor.get_storage_scheme();
        let key_store = processor.get_key_store();
        let payment_method = payment_data.payment_attempt.payment_method;
        let browser_info = payment_data.payment_attempt.browser_info.clone();
        let frm_message = payment_data.frm_message.clone();
        let capture_method = payment_data.payment_attempt.capture_method;

        let default_status_result = (
            storage_enums::IntentStatus::Processing,
            storage_enums::AttemptStatus::Pending,
            (None, None),
        );
        let status_handler_for_frm_results = |frm_suggestion: FrmSuggestion| match frm_suggestion {
            FrmSuggestion::FrmCancelTransaction => (
                storage_enums::IntentStatus::Failed,
                storage_enums::AttemptStatus::Failure,
                frm_message.map_or((None, None), |fraud_check| {
                    (
                        Some(Some(fraud_check.frm_status.to_string())),
                        Some(
                            fraud_check
                                .frm_reason
                                .map(|reason| match reason {
                                    serde_json::Value::String(s) => s,
                                    other => other.to_string(),
                                })
                                .or(fraud_check.frm_error),
                        ),
                    )
                }),
            ),
            FrmSuggestion::FrmManualReview => (
                storage_enums::IntentStatus::RequiresMerchantAction,
                storage_enums::AttemptStatus::Unresolved,
                (None, None),
            ),
            FrmSuggestion::FrmAuthorizeTransaction => (
                storage_enums::IntentStatus::RequiresCapture,
                storage_enums::AttemptStatus::Authorized,
                (None, None),
            ),
        };

        let status_handler_for_authentication_results =
            |authentication: &hyperswitch_domain_models::authentication::Authentication| {
                if authentication.authentication_status.is_failed() {
                    (
                        storage_enums::IntentStatus::Failed,
                        storage_enums::AttemptStatus::Failure,
                        (
                            Some(Some("EXTERNAL_AUTHENTICATION_FAILURE".to_string())),
                            Some(Some("external authentication failure".to_string())),
                        ),
                    )
                } else if authentication.is_separate_authn_required() {
                    (
                        storage_enums::IntentStatus::RequiresCustomerAction,
                        storage_enums::AttemptStatus::AuthenticationPending,
                        (None, None),
                    )
                } else {
                    default_status_result.clone()
                }
            };

        let (intent_status, attempt_status, (error_code, error_message)) =
            match (frm_suggestion, payment_data.authentication.as_ref()) {
                (Some(frm_suggestion), _) => status_handler_for_frm_results(frm_suggestion),
                (_, Some(authentication_details)) => status_handler_for_authentication_results(
                    &authentication_details.authentication,
                ),
                _ => default_status_result,
            };

        let connector = payment_data.payment_attempt.connector.clone();
        let account_information = payment_data.payment_attempt.account_information.clone();
        let merchant_connector_id = payment_data.payment_attempt.merchant_connector_id.clone();
        let connector_request_reference_id = payment_data
            .payment_attempt
            .connector_request_reference_id
            .clone();

        let straight_through_algorithm = payment_data
            .payment_attempt
            .straight_through_algorithm
            .clone();
        let payment_token = payment_data.token.clone();
        let payment_method_type = payment_data.payment_attempt.payment_method_type;
        let profile_id = payment_data
            .payment_intent
            .profile_id
            .as_ref()
            .get_required_value("profile_id")
            .change_context(errors::ApiErrorResponse::InternalServerError)?;

        let customer_id = payment_data.payment_intent.customer_id.as_ref();

        let payment_experience = payment_data.payment_attempt.payment_experience;
        let dimensions = dimensions.with_profile_id(profile_id.clone());
        let additional_pm_data = payment_data
            .payment_method_data
            .as_ref()
            .async_map(|payment_method_data| async {
                helpers::get_additional_payment_data(
                    payment_method_data,
                    &*state.store,
                    state.superposition_service.as_ref(),
                    &dimensions,
                    customer_id,
                    payment_data.payment_method_token.as_ref(),
                )
                .await
            })
            .await
            .transpose()?
            .flatten();

        let encoded_additional_pm_data = additional_pm_data
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to encode additional pm data")?;

        let customer_details = payment_data.payment_intent.customer_details.clone();
        let business_sub_label = payment_data.payment_attempt.business_sub_label.clone();
        let authentication_type = payment_data.payment_attempt.authentication_type;

        let (shipping_address_id, billing_address_id, payment_method_billing_address_id) = (
            payment_data.payment_intent.shipping_address_id.clone(),
            payment_data.payment_intent.billing_address_id.clone(),
            payment_data
                .payment_attempt
                .payment_method_billing_address_id
                .clone(),
        );

        let customer_id = payment_data.payment_intent.customer_id.clone();
        let return_url = payment_data.payment_intent.return_url.take();
        let setup_future_usage = payment_data.payment_intent.setup_future_usage;
        let off_session = payment_data.is_saved_card_cit().then_some(false);
        let business_label = payment_data.payment_intent.business_label.clone();
        let business_country = payment_data.payment_intent.business_country;
        let description = payment_data.payment_intent.description.take();
        let statement_descriptor_name =
            payment_data.payment_intent.statement_descriptor_name.take();
        let statement_descriptor_suffix = payment_data
            .payment_intent
            .statement_descriptor_suffix
            .take();
        let order_details = payment_data.payment_intent.order_details.clone();
        let metadata = payment_data.payment_intent.metadata.clone();
        let frm_metadata = payment_data.payment_intent.frm_metadata.clone();

        let client_source = header_payload
            .client_source
            .clone()
            .or(payment_data.payment_attempt.client_source.clone());
        let client_version = header_payload
            .client_version
            .clone()
            .or(payment_data.payment_attempt.client_version.clone());

        let m_payment_data_payment_attempt = payment_data.payment_attempt.clone();
        let m_payment_method_id =
            payment_data
                .payment_attempt
                .payment_method_id
                .clone()
                .or(payment_data
                    .payment_method_info
                    .as_ref()
                    .map(|payment_method| payment_method.payment_method_id.clone()));
        let m_browser_info = browser_info.clone();
        let m_connector = connector.clone();
        let m_capture_method = capture_method;
        let m_payment_token = payment_token.clone();
        let m_additional_pm_data = encoded_additional_pm_data
            .clone()
            .or(payment_data.payment_attempt.payment_method_data.clone());
        let m_business_sub_label = business_sub_label.clone();
        let m_straight_through_algorithm = straight_through_algorithm.clone();
        let m_error_code = error_code.clone();
        let m_error_message = error_message.clone();
        let m_fingerprint_id = payment_data.payment_attempt.fingerprint_id.clone();
        let m_fingerprint_type = payment_data.payment_attempt.fingerprint_type;
        let m_db = state.clone().store;
        let surcharge_amount = payment_data
            .payment_attempt
            .net_amount
            .get_surcharge_amount();
        let tax_amount = payment_data
            .surcharge_details
            .as_ref()
            .map(|surcharge_details| surcharge_details.tax_on_surcharge_amount);

        let (
            external_three_ds_authentication_attempted,
            external_threeds_authentication_type,
            authentication_connector,
            authentication_id,
        ) = match payment_data.authentication.as_ref() {
            Some(authentication_store) => (
                Some(
                    authentication_store
                        .authentication
                        .is_separate_authn_required(),
                ),
                authentication_store.authentication.authentication_type,
                authentication_store
                    .authentication
                    .authentication_connector
                    .clone(),
                Some(
                    authentication_store
                        .authentication
                        .authentication_id
                        .clone(),
                ),
            ),
            None => (None, None, None, None),
        };

        let card_discovery = payment_data.get_card_discovery_for_card_payment_method();
        let installment_data = payment_data.get_installment_details().cloned();
        let is_stored_credential = helpers::is_stored_credential(
            &payment_data.recurring_details,
            &payment_data.pm_token,
            payment_data.mandate_id.is_some(),
            payment_data.payment_attempt.is_stored_credential,
        );
        let m_active_frm_id = payment_data
            .frm_message
            .as_ref()
            .map(|fraud_check| fraud_check.frm_id.clone());
        let cloned_key_store = key_store.clone();
        let payment_attempt_fut = tokio::spawn(
            async move {
                m_db.update_payment_attempt_with_attempt_id(
                    m_payment_data_payment_attempt,
                    storage::PaymentAttemptUpdate::ConfirmUpdate {
                        setup_future_usage_applied: payment_data
                            .payment_attempt
                            .setup_future_usage_applied,
                        currency: payment_data.currency,
                        status: attempt_status,
                        payment_method,
                        authentication_type,
                        capture_method: m_capture_method,
                        browser_info: m_browser_info,
                        connector: m_connector,
                        account_information,
                        payment_token: m_payment_token,
                        payment_method_data: m_additional_pm_data,
                        payment_method_type,
                        payment_experience,
                        business_sub_label: m_business_sub_label,
                        straight_through_algorithm: m_straight_through_algorithm,
                        error_code: m_error_code,
                        error_message: m_error_message,
                        updated_by: storage_scheme.inner().to_string(),
                        merchant_connector_id,
                        external_three_ds_authentication_attempted,
                        external_threeds_authentication_type,
                        authentication_connector,
                        authentication_id,
                        payment_method_billing_address_id,
                        fingerprint_id: m_fingerprint_id,
                        fingerprint_type: m_fingerprint_type,
                        payment_method_id: m_payment_method_id,
                        client_source,
                        client_version,
                        customer_acceptance: payment_data
                            .payment_attempt
                            .customer_acceptance
                            .clone(),
                        net_amount:
                            hyperswitch_domain_models::payments::payment_attempt::NetAmount::new(
                                payment_data.payment_attempt.net_amount.get_order_amount(),
                                payment_data.payment_intent.shipping_cost,
                                payment_data
                                    .payment_attempt
                                    .net_amount
                                    .get_order_tax_amount(),
                                surcharge_amount,
                                tax_amount,
                                payment_data
                                    .payment_attempt
                                    .net_amount
                                    .get_installment_interest(),
                                payment_data.payment_attempt.net_amount.get_offer_amount(),
                            ),

                        connector_mandate_detail: payment_data
                            .payment_attempt
                            .connector_mandate_detail
                            .clone(),
                        card_discovery,
                        routing_approach: payment_data.payment_attempt.routing_approach.clone(),
                        connector_request_reference_id,
                        network_transaction_id: payment_data
                            .payment_attempt
                            .network_transaction_id
                            .clone(),
                        network_transaction_link_id: payment_data
                            .payment_attempt
                            .network_transaction_link_id
                            .clone(),
                        is_stored_credential,
                        request_extended_authorization: payment_data
                            .payment_attempt
                            .request_extended_authorization,
                        tokenization: payment_data.payment_attempt.get_tokenization_strategy(),
                        installment_data,
                        external_surcharge_details: payment_data
                            .payment_attempt
                            .external_surcharge_details
                            .clone(),
                        applied_offer_details: payment_data
                            .payment_attempt
                            .applied_offer_details
                            .clone(),
                        applied_overrides: payment_data.payment_attempt.applied_overrides.clone(),
                        active_frm_id: m_active_frm_id,
                    },
                    storage_scheme,
                    &cloned_key_store,
                )
                .map(|x| x.to_not_found_response(errors::ApiErrorResponse::PaymentNotFound))
                .await
            }
            .instrument(tracing::debug_span!("payment_attempt")),
        );

        let billing_address = payment_data.address.get_payment_billing();
        let key_manager_state = state.into();
        let billing_details = billing_address
            .async_map(|billing_details| {
                create_encrypted_data(
                    &key_manager_state,
                    key_store,
                    billing_details,
                    common_utils::type_name!(diesel_models::payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt billing details")?;

        let shipping_address = payment_data.address.get_shipping();
        let shipping_details = shipping_address
            .async_map(|shipping_details| {
                create_encrypted_data(
                    &key_manager_state,
                    key_store,
                    shipping_details,
                    common_utils::type_name!(diesel_models::payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt shipping details")?;

        let m_payment_data_payment_intent = payment_data.payment_intent.clone();
        let m_customer_id = customer_id.clone();
        let m_shipping_address_id = shipping_address_id.clone();
        let m_billing_address_id = billing_address_id.clone();
        let m_return_url = return_url.clone();
        let m_business_label = business_label.clone();
        let m_description = description.clone();
        let m_statement_descriptor_name = statement_descriptor_name.clone();
        let m_statement_descriptor_suffix = statement_descriptor_suffix.clone();
        let m_order_details = order_details.clone();
        let m_metadata = metadata.clone();
        let m_frm_metadata = frm_metadata.clone();
        let m_db = state.clone().store;
        let m_storage_scheme = storage_scheme.inner().to_string();
        let session_expiry = m_payment_data_payment_intent.session_expiry;
        let m_key_store = key_store.clone();
        let is_payment_processor_token_flow =
            payment_data.payment_intent.is_payment_processor_token_flow;
        let payment_intent_fut = tokio::spawn(
            async move {
                m_db.update_payment_intent(
                    m_payment_data_payment_intent,
                    storage::PaymentIntentUpdate::Update(Box::new(PaymentIntentUpdateFields {
                        amount: payment_data.payment_intent.amount,
                        currency: payment_data.currency,
                        setup_future_usage,
                        off_session,
                        status: intent_status,
                        customer_id: m_customer_id,
                        shipping_address_id: m_shipping_address_id,
                        billing_address_id: m_billing_address_id,
                        return_url: m_return_url,
                        business_country,
                        business_label: m_business_label,
                        description: m_description,
                        statement_descriptor_name: m_statement_descriptor_name,
                        statement_descriptor_suffix: m_statement_descriptor_suffix,
                        billing_descriptor: payment_data.payment_intent.billing_descriptor.clone(),
                        order_details: m_order_details,
                        metadata: m_metadata,
                        connector_metadata: payment_data.payment_intent.connector_metadata.clone(),
                        payment_confirm_source: header_payload.payment_confirm_source,
                        updated_by: m_storage_scheme,
                        fingerprint_id: None,
                        session_expiry,
                        request_external_three_ds_authentication: None,
                        frm_metadata: m_frm_metadata,
                        customer_details,
                        merchant_order_reference_id: None,
                        billing_details,
                        shipping_details,
                        is_payment_processor_token_flow,
                        tax_details: None,
                        force_3ds_challenge: payment_data.payment_intent.force_3ds_challenge,
                        is_iframe_redirection_enabled: payment_data
                            .payment_intent
                            .is_iframe_redirection_enabled,
                        is_confirm_operation: true, // Indicates that this is a confirm operation
                        is_account_funded_transaction: payment_data
                            .payment_intent
                            .is_account_funded_transaction,
                        recipient_details: payment_data.payment_intent.recipient_details.clone(),
                        sender_details: payment_data.payment_intent.sender_details.clone(),
                        payment_channel: payment_data.payment_intent.payment_channel,
                        feature_metadata: payment_data.payment_intent.feature_metadata.clone(),
                        tax_status: payment_data.payment_intent.tax_status,
                        discount_amount: payment_data.payment_intent.discount_amount,
                        order_date: payment_data.payment_intent.order_date,
                        shipping_amount_tax: payment_data.payment_intent.shipping_amount_tax,
                        value_added_tax_amount: payment_data.payment_intent.value_added_tax_amount,
                        value_added_tax_percent: payment_data
                            .payment_intent
                            .value_added_tax_percent,
                        vat_invoice_reference_number: payment_data
                            .payment_intent
                            .vat_invoice_reference_number
                            .clone(),
                        order_commodity_code: payment_data
                            .payment_intent
                            .order_commodity_code
                            .clone(),
                        duty_amount: payment_data.payment_intent.duty_amount,
                        enable_partial_authorization: payment_data
                            .payment_intent
                            .enable_partial_authorization,
                        enable_overcapture: payment_data.payment_intent.enable_overcapture,
                        shipping_cost: None,
                        installment_options: payment_data
                            .payment_intent
                            .installment_options
                            .clone(),
                        profile_acquirer_id: payment_data
                            .payment_intent
                            .profile_acquirer_id
                            .clone(),
                        external_surcharge_strategy: payment_data
                            .payment_intent
                            .external_surcharge_strategy,
                        external_surcharge_applicable: payment_data
                            .payment_intent
                            .external_surcharge_applicable,
                        enable_avs_check: payment_data.payment_intent.enable_avs_check,
                        enable_account_name_verification: payment_data
                            .payment_intent
                            .enable_account_name_verification,
                        settlement_conclusion_applied: payment_data
                            .payment_intent
                            .settlement_conclusion_applied,
                    })),
                    &m_key_store,
                    storage_scheme,
                )
                .map(|x| x.to_not_found_response(errors::ApiErrorResponse::PaymentNotFound))
                .await
            }
            .instrument(tracing::debug_span!("payment_intent")),
        );

        let (payment_intent, payment_attempt) = tokio::try_join!(
            utils::flatten_join_error(payment_intent_fut),
            utils::flatten_join_error(payment_attempt_fut),
        )?;

        payment_data.payment_intent = payment_intent;
        payment_data.payment_attempt = payment_attempt;

        let client_src = payment_data.payment_attempt.client_source.clone();
        let client_ver = payment_data.payment_attempt.client_version.clone();

        let frm_message = payment_data.frm_message.clone();
        req_state
            .event_context
            .event(AuditEvent::new(AuditEventType::PaymentConfirm {
                client_src,
                client_ver,
                frm_message: Box::new(frm_message),
            }))
            .with(payment_data.to_event())
            .emit();
        Ok((Box::new(self), payment_data))
    }
}

#[async_trait]
impl<F: Send + Clone + Sync> ValidateRequest<F, api::PaymentsRequest, PaymentData<F>>
    for PaymentConfirm
{
    #[instrument(skip_all)]
    fn validate_request<'a, 'b>(
        &'b self,
        request: &api::PaymentsRequest,
        processor: &'a domain::Processor,
    ) -> RouterResult<(PaymentConfirmOperation<'b, F>, operations::ValidateResult)> {
        helpers::validate_customer_information(request)?;

        if let Some(amount) = request.amount {
            helpers::validate_max_amount(amount)?;
        }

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
        request.validate_stored_credential().change_context(
            errors::ApiErrorResponse::InvalidRequestData {
                message:
                    "is_stored_credential should be true when reusing stored payment method data"
                        .to_string(),
            },
        )?;
        let payment_id = request
            .payment_id
            .clone()
            .ok_or(report!(errors::ApiErrorResponse::PaymentNotFound))?;

        let _request_straight_through: Option<api::routing::StraightThroughAlgorithm> = request
            .routing
            .clone()
            .map(|val| val.parse_value("RoutingAlgorithm"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidRequestData {
                message: "Invalid straight through routing rules format".to_string(),
            })
            .attach_printable("Invalid straight through routing rules format")?;

        request.validate_installment_options().map_err(|err| {
            let message = format!("invalid installment options: {err}");
            err.change_context(errors::ApiErrorResponse::InvalidRequestData { message })
        })?;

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

/// Apply a confirm-time Offer Engine offer before the PSP call. No-op when the
/// request carries no offer. An attempt is locked to its applied offer: the same
/// offer re-requested is idempotent, a different one is rejected.
#[cfg(feature = "v1")]
async fn apply_offer_engine_offer<F: Clone + Send + Sync>(
    state: &SessionState,
    request: &api::PaymentsRequest,
    platform: &domain::Platform,
    payment_data: PaymentData<F>,
) -> RouterResult<PaymentData<F>> {
    // First launch supports a single offer; reject multiple rather than picking one.
    let requested_offer_id = match request
        .offer_details
        .as_ref()
        .map(|details| details.offer_quote_ids.as_slice())
    {
        None | Some([]) => None,
        Some([offer_quote_id]) => Some(offer_quote_id.clone()),
        Some(_) => {
            return Err(report!(errors::ApiErrorResponse::PreconditionFailed {
                message: "Only a single offer can be applied to a payment".to_string(),
            }))
        }
    };

    let existing_offer_quote_id = payment_data
        .payment_attempt
        .applied_offer_details
        .as_ref()
        .map(|existing| existing.inner().offer_quote_id.clone());

    match (existing_offer_quote_id, requested_offer_id) {
        (_, None) => Ok(payment_data),
        (Some(existing), Some(requested)) if existing == requested => Ok(payment_data),
        (Some(_), Some(_)) => Err(report!(errors::ApiErrorResponse::PreconditionFailed {
            message: "A different offer is already applied to this payment attempt".to_string(),
        })),
        (None, Some(requested)) => {
            Box::pin(apply_selected_offer(
                state,
                platform,
                requested,
                request.payment_token.as_deref(),
                payment_data,
            ))
            .await
        }
    }
}

/// Call Offer Engine `/apply` for the selected quote and persist the applied
/// offer on the attempt before the PSP call.
#[cfg(feature = "v1")]
async fn apply_selected_offer<F: Clone + Send + Sync>(
    state: &SessionState,
    platform: &domain::Platform,
    offer_quote_id: String,
    payment_token: Option<&str>,
    mut payment_data: PaymentData<F>,
) -> RouterResult<PaymentData<F>> {
    let processor = platform.get_processor();
    // An offer was selected, so Offer Engine must be available. Target config at
    // merchant/org/profile (same as eligibility) so overrides resolve consistently.
    let profile_id = payment_data
        .payment_intent
        .profile_id
        .clone()
        .ok_or(report!(errors::ApiErrorResponse::PreconditionFailed {
            message: "Profile is required to apply an offer".to_string(),
        }))?;
    let offer_dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(processor.get_processor_merchant_id())
        .with_organization_id(processor.get_account().get_org_id().clone())
        .with_profile_id(profile_id.clone());
    let offer_config = match offer_engine::resolve_offer_engine_credential_source(
        state,
        &offer_dimensions,
    )
    .await
    {
        offer_engine::OfferEngineCredentialSource::None => {
            return Err(report!(errors::ApiErrorResponse::PreconditionFailed {
                message: "Offer Engine is not available for this offer selection".to_string(),
            }));
        }
        offer_engine::OfferEngineCredentialSource::Application => {
            offer_engine::OfferEngineCredentialSource::resolve_application_offer_config(state)
        }
        offer_engine::OfferEngineCredentialSource::Merchant => {
            offer_engine::OfferEngineCredentialSource::resolve_merchant_offer_config(
                state,
                processor.get_account(),
            )
        }
    }
    .change_context(errors::ApiErrorResponse::PreconditionFailed {
        message: "Offer Engine is not available for this offer selection".to_string(),
    })?;

    let processor_merchant_id = processor.get_processor_merchant_id();
    let payment_id = payment_data.payment_attempt.payment_id.clone();

    // Recover the eligibility quote stored at `/eligibility`.
    let quote = payments::client_session::ClientSessionManager::get_offer_quote(
        state,
        &processor_merchant_id,
        &payment_id,
        &offer_quote_id,
    )
    .await?
    .ok_or(report!(errors::ApiErrorResponse::PreconditionFailed {
        message: "Offer quote not found or expired".to_string(),
    }))?;

    let currency = payment_data.payment_attempt.currency.ok_or(report!(
        errors::ApiErrorResponse::PreconditionFailed {
            message: "Payment currency is required to apply an offer".to_string(),
        }
    ))?;

    // Forward the same payment-method attributes eligibility sent, sourced from the
    // resolved attempt and card data, so `/apply` matches the `/list` quote.
    let payment_method_type = payment_data
        .payment_attempt
        .payment_method
        .map(|payment_method| payment_method.to_string().to_uppercase())
        .ok_or(report!(errors::ApiErrorResponse::PreconditionFailed {
            message: "Payment method is required to apply an offer".to_string(),
        }))?;
    // Reconstruct the card `/eligibility` quoted against, so `/apply` sends the same
    // BIN + `card_alias`: use the request card (fresh) if present, else dereference the
    // saved `payment_token` to the real card from the locker (same as `/eligibility`).
    let offer_pmd = match payment_data
        .payment_method_data
        .clone()
        .map(domain::EligibilityPaymentMethodData::from)
        .filter(|offer_pmd| offer_pmd.get_card_data().is_some())
    {
        Some(offer_pmd) => Some(offer_pmd),
        None => payment_token
            .zip(payment_data.payment_attempt.payment_method)
            .async_map(|(payment_token, payment_method)| async move {
                Box::pin(
                    payments::PaymentEligibilityData::resolve_payment_token_to_method_data(
                        state,
                        platform,
                        &hyperswitch_masking::Secret::new(payment_token.to_owned()),
                        payment_method,
                        &profile_id,
                    ),
                )
                .await
            })
            .await
            .transpose()?
            .flatten(),
    };

    let offer_card = offer_pmd
        .as_ref()
        .and_then(|offer_pmd| offer_pmd.get_card_data());

    let card_alias = match offer_card.map(|card| &card.card_number) {
        Some(card_number) => Some(
            offer_engine::velocity::generate_card_alias(
                state,
                processor.get_account(),
                card_number,
            )
            .await
            .change_context(errors::ApiErrorResponse::PreconditionFailed {
                message: "Cannot apply offer: card velocity key unavailable".to_string(),
            })?,
        ),
        None => None,
    };

    let ctx = offer_engine::apply::OfferApplyContext {
        payment_id,
        attempt_id: payment_data.payment_attempt.attempt_id.clone(),
        order_amount: payment_data.payment_attempt.net_amount.get_order_amount(),
        currency,
        customer_id: payment_data.payment_intent.customer_id.clone(),
        payment_method_type,
        payment_method: offer_card.and_then(|card| {
            card.card_network
                .as_ref()
                .map(|network| network.to_string())
        }),
        card_bin: offer_pmd
            .as_ref()
            .and_then(|offer_pmd| offer_pmd.get_offer_card_bin())
            .map(hyperswitch_masking::Secret::new),
        card_type: offer_card.and_then(|card| card.card_type.clone()),
        bank_code: offer_card.and_then(|card| card.bank_code.clone()),
        card_country: offer_card.and_then(|card| card.card_issuing_country.clone()),
        card_alias,
    };

    let applied = Box::pin(offer_engine::apply::run_offer_apply(
        state,
        offer_config,
        &offer_engine::apply::OfferQuoteRef {
            offer_id: quote.offer_id,
            offer_amount: quote.offer_amount,
            currency: quote.currency,
        },
        ctx,
    ))
    .await
    .change_context(errors::ApiErrorResponse::PreconditionFailed {
        message: "Offer Engine /apply failed or did not match the eligibility quote".to_string(),
    })?;

    let applied_offer_details = common_types::payments::AppliedOfferDetails::V1(
        common_types::payments::AppliedOfferDetailsV1 {
            offer_quote_id,
            offer_engine_merchant_id: applied.offer_engine_merchant_id,
            offer_engine_txn_id: applied.offer_engine_txn_id,
            offer_id: applied.offer_id,
            offer_amount: applied.offer_amount,
            currency: applied.currency,
        },
    );

    // Offer-adjust the in-memory attempt; the confirm UpdateTracker (`ConfirmUpdate`)
    // persists both the offer-adjusted net amount and `applied_offer_details`, so no
    // standalone DB write is needed here (mirrors surcharge).
    payment_data
        .payment_attempt
        .net_amount
        .set_offer_amount(Some(applied.offer_amount));
    payment_data.payment_attempt.applied_offer_details = Some(applied_offer_details);

    Ok(payment_data)
}
