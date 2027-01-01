use api_models::{
    agentic_payments::{
        AgenticCustomerAction, AgenticInstructionCancelRequest, AgenticInstructionCancelResponse,
        AgenticInstructionCreateRequest, AgenticInstructionCreateResponse,
        AgenticInstructionSessionResponse, AgenticMandateResponse,
    },
    enums,
};
use common_types::agentic_payments::AgenticInstructionSession;
use common_utils::{errors::ReportSwitchExt, fp_utils::when, id_type};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{PeekInterface, Secret};
use payment_methods::client::RetrievePaymentMethodV1Request;
use router_env::logger;
use time::{Duration, OffsetDateTime, PrimitiveDateTime};

use super::{
    client::AgenticTokenizationClient,
    transformers,
    types::{InstructionCancelStatus, InstructionSetupRequest, Purchase},
};
use crate::{
    consts,
    core::{
        errors::{self, RouterResponse, RouterResult, StorageErrorExt},
        payment_methods::transformers::retrieve_pm_modular_service_call,
        payments::helpers as payment_helpers,
    },
    headers,
    routes::{agentic_payments::callback_routes::AgenticInstructionCallbackRoute, SessionState},
    services,
    types::domain,
};

pub async fn create_instruction(
    state: SessionState,
    processor: domain::Processor,
    provider_merchant_id: domain::ProviderMerchantId,
    profile: Option<domain::Profile>,
    customer_id: id_type::GlobalCustomerId,
    request: AgenticInstructionCreateRequest,
) -> RouterResponse<AgenticInstructionCreateResponse> {
    super::validate_agentic_payments_enabled(&state, &processor).await?;
    request.validate().switch()?;
    let profile_id = profile.map(|profile| profile.get_id().clone()).ok_or(
        errors::ApiErrorResponse::MissingRequiredField {
            field_name: headers::X_PROFILE_ID.into(),
        },
    )?;
    let mut purchases = Vec::with_capacity(request.agentic_mandates.len());
    for agentic_mandate in request.agentic_mandates {
        let store = state
            .accounts_store
            .find_business_profile_by_merchant_id_profile_id(
                processor.get_key_store(),
                processor.get_account().get_id(),
                &agentic_mandate.profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: agentic_mandate.profile_id.get_string_repr().to_owned(),
            })?;
        purchases.push(Purchase {
            id: agentic_mandate.order_reference_id,
            amount: transformers::major_amount(agentic_mandate.amount, agentic_mandate.currency)
                .switch()?,
            currency: agentic_mandate.currency,
            merchant: store.get_agentic_store_details()?.into(),
            valid_until: agentic_mandate
                .effective_until
                .map(|effective_until| effective_until.assume_utc().unix_timestamp()),
            items: transformers::order_items(
                agentic_mandate.order_details,
                agentic_mandate.currency,
            )
            .switch()?,
        });
    }
    // The payment methods service is called as the processor, like every other payment server call
    // to it; it finds the card under the provider itself
    let card_reference = get_agentic_card_reference(
        &state,
        processor.get_account().get_id(),
        &profile_id,
        &customer_id,
        &request.payment_method_id,
    )
    .await?;

    let session_id = common_utils::generate_id(
        consts::ID_LENGTH,
        consts::AGENTIC_INSTRUCTION_SESSION_ID_PREFIX,
    );
    let callback_url =
        AgenticInstructionCallbackRoute::redirect_response_url(&state.base_url, &session_id);
    let setup = AgenticTokenizationClient::new(&state, processor.get_account())?
        .setup_instruction(
            &state,
            InstructionSetupRequest {
                customer_id: customer_id.clone(),
                card_reference,
                purchase_type: request.purchase_type.into(),
                return_url: callback_url.url().peek().clone(),
                consumer_prompt: request.consumer_prompt,
                purchases,
            },
        )
        .await
        .switch()?;
    let agentic_mandates = setup
        .mandates
        .into_iter()
        .map(|mandate| AgenticMandateResponse {
            agentic_mandate_id: mandate.mandate_id,
            order_reference_id: mandate.purchase_id,
            effective_until: mandate
                .valid_until
                .and_then(|valid_until| OffsetDateTime::from_unix_timestamp(valid_until).ok())
                .map(|valid_until| PrimitiveDateTime::new(valid_until.date(), valid_until.time())),
        })
        .collect();

    callback_url
        .persist(&state, processor.get_account().get_id(), setup.expires_in)
        .await
        .attach_printable("Failed to store the agentic instruction callback token")?;
    store_instruction_session(
        &state,
        &session_id,
        &AgenticInstructionSession {
            merchant_id: provider_merchant_id.inner().clone(),
            processor_merchant_id: processor.get_account().get_id().clone(),
            profile_id,
            customer_id,
            tokenization_session_id: setup.session_id,
            instruction_id: setup.instruction_id.clone(),
            return_url: request.return_url,
        },
        setup
            .expires_in
            .saturating_add(consts::AGENTIC_INSTRUCTION_SESSION_READ_EXPIRY),
    )
    .await?;

    Ok(services::ApplicationResponse::Json(
        AgenticInstructionCreateResponse {
            instruction_id: setup.instruction_id,
            purchase_type: request.purchase_type,
            agentic_mandates,
            customer_action: AgenticCustomerAction {
                session_id,
                auth_url: setup.auth_url,
                expires_at: common_utils::date_time::now()
                    .saturating_add(Duration::seconds(setup.expires_in)),
            },
        },
    ))
}

pub async fn customer_return(
    state: SessionState,
    processor: domain::Processor,
    session_id: String,
) -> RouterResponse<()> {
    let session = find_instruction_session(&state, &session_id).await?;
    let status = get_instruction_session_status(
        &state,
        processor.get_account(),
        session_id.clone(),
        &session,
    )
    .await
    .map(|session_status| session_status.status)
    .unwrap_or_else(|error| {
        logger::error!(
            ?error,
            "Failed to get the agentic instruction session's status"
        );
        enums::AgenticInstructionSessionStatus::RequiresCustomerAction
    });

    let profile = state
        .accounts_store
        .find_business_profile_by_merchant_id_profile_id(
            processor.get_key_store(),
            processor.get_account().get_id(),
            &session.profile_id,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
            id: session.profile_id.get_string_repr().to_owned(),
        })?;
    let return_url = session
        .return_url
        .add_query_params(("status", &status.to_string()))
        .add_query_params(("session_id", &session_id));

    Ok(services::ApplicationResponse::JsonForRedirection(
        payment_helpers::make_url_with_signature(return_url.get_string_repr(), &profile)?,
    ))
}

pub async fn retrieve_instruction_session(
    state: SessionState,
    processor: domain::Processor,
    session_id: String,
) -> RouterResponse<AgenticInstructionSessionResponse> {
    let session = find_instruction_session(&state, &session_id).await?;
    let merchant_account = processor.get_account();
    when(
        &session.processor_merchant_id != merchant_account.get_id(),
        || {
            Err(report!(errors::ApiErrorResponse::GenericNotFoundError {
                message: "agentic instruction session does not exist or has expired".to_string(),
            }))
        },
    )?;
    Ok(services::ApplicationResponse::Json(
        get_instruction_session_status(&state, merchant_account, session_id, &session).await?,
    ))
}

pub async fn cancel_instruction(
    state: SessionState,
    processor: domain::Processor,
    customer_id: id_type::GlobalCustomerId,
    request: AgenticInstructionCancelRequest,
) -> RouterResponse<AgenticInstructionCancelResponse> {
    let cancelled = AgenticTokenizationClient::new(&state, processor.get_account())?
        .cancel_instruction(&state, customer_id, request.instruction_id.clone())
        .await
        .switch()?;
    let status = match cancelled.status {
        InstructionCancelStatus::Cancelled => enums::AgenticInstructionSessionStatus::Revoked,
        InstructionCancelStatus::Unknown => {
            enums::AgenticInstructionSessionStatus::RequiresCustomerAction
        }
    };

    Ok(services::ApplicationResponse::Json(
        AgenticInstructionCancelResponse {
            instruction_id: request.instruction_id,
            status,
        },
    ))
}

async fn get_agentic_card_reference(
    state: &SessionState,
    processor_merchant_id: &id_type::MerchantId,
    profile_id: &id_type::ProfileId,
    customer_id: &id_type::GlobalCustomerId,
    payment_method_id: &str,
) -> RouterResult<Secret<String>> {
    let payment_method = retrieve_pm_modular_service_call(
        state,
        processor_merchant_id,
        profile_id,
        RetrievePaymentMethodV1Request {
            payment_method_id: api_models::payment_methods::PaymentMethodId {
                payment_method_id: payment_method_id.to_owned(),
            },
            modular_service_prefix: state.conf.micro_services.payment_methods_prefix.0.clone(),
            fetch_raw_detail: false,
            force_sync: false,
        },
    )
    .await?;
    let is_customers_card = payment_method
        .customer_id
        .as_ref()
        .is_some_and(|card_customer_id| {
            card_customer_id.get_string_repr() == customer_id.get_string_repr()
        });
    let is_agentic_card =
        payment_method.network_token_requestor == Some(enums::NetworkTokenRequestor::Agentic);

    (is_customers_card && is_agentic_card)
        .then_some(payment_method.network_token_requestor_reference_id)
        .flatten()
        .ok_or_else(|| {
            report!(errors::ApiErrorResponse::PreconditionFailed {
                message: "agentic_card_not_enrolled: the payment method isn't the customer's card enrolled for agentic payments".to_string(),
            })
        })
}

async fn get_instruction_session_status(
    state: &SessionState,
    merchant_account: &domain::MerchantAccount,
    session_id: String,
    session: &AgenticInstructionSession,
) -> RouterResult<AgenticInstructionSessionResponse> {
    let client = AgenticTokenizationClient::new(state, merchant_account)?;
    let session_status = client
        .session_status(state, session.tokenization_session_id.clone())
        .await
        .switch()?;
    match session_status {
        Some(session_status) => Ok(AgenticInstructionSessionResponse {
            session_id,
            status: session_status.status.into(),
            instruction_id: session.instruction_id.clone(),
            error_message: session_status.error_message,
        }),
        None => {
            let status = client
                .instruction_status(
                    state,
                    session.instruction_id.clone(),
                    session.customer_id.clone(),
                )
                .await
                .switch()?
                .map(|instruction| instruction.status.into())
                .unwrap_or(enums::AgenticInstructionSessionStatus::Expired);
            Ok(AgenticInstructionSessionResponse {
                session_id,
                status,
                instruction_id: session.instruction_id.clone(),
                error_message: None,
            })
        }
    }
}

fn instruction_session_key(session_id: &str) -> String {
    format!(
        "{}_{session_id}",
        consts::AGENTIC_INSTRUCTION_SESSION_KEY_PREFIX
    )
}

async fn store_instruction_session(
    state: &SessionState,
    session_id: &str,
    session: &AgenticInstructionSession,
    expiry: i64,
) -> RouterResult<()> {
    state
        .store
        .get_redis_conn()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?
        .serialize_and_set_key_with_expiry(
            &instruction_session_key(session_id).as_str().into(),
            session,
            expiry,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to store the agentic instruction session")
}

async fn find_instruction_session(
    state: &SessionState,
    session_id: &str,
) -> RouterResult<AgenticInstructionSession> {
    state
        .store
        .get_redis_conn()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?
        .get_and_deserialize_key::<AgenticInstructionSession>(
            &instruction_session_key(session_id).as_str().into(),
            "AgenticInstructionSession",
        )
        .await
        .change_context(errors::ApiErrorResponse::GenericNotFoundError {
            message: "agentic instruction session does not exist or has expired".to_string(),
        })
}
