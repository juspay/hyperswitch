use api_models::agentic_payments::{
    AgenticCustomerAction, AgenticInstructionCancelRequest, AgenticInstructionCancelResponse,
    AgenticInstructionCreateRequest, AgenticInstructionCreateResponse,
    AgenticInstructionSessionResponse, AgenticMandateResponse, MerchantData,
};
use common_enums::enums;
use common_types::agentic_payments::AgenticInstructionSession;
use common_utils::{
    errors::ReportSwitchExt,
    fp_utils::when,
    id_type,
    types::{MinorUnit, Url},
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{PeekInterface, Secret};
use payment_methods::client::RetrievePaymentMethodV1Request;
use router_env::logger;
use time::Duration;

use super::{
    client::AgenticTokenizationClient,
    transformers,
    types::{
        InstructionCancelStatus, InstructionSetupRequest, InstructionStatus, Purchase,
        SessionStatus,
    },
};
use crate::{
    consts,
    core::{
        errors::{self, RouterResponse, RouterResult, StorageErrorExt},
        payment_methods::transformers::retrieve_pm_modular_service_call,
        payments::helpers as payment_helpers,
    },
    routes::{agentic_payments::callback_routes::AgenticInstructionCallbackRoute, SessionState},
    services,
    types::domain,
};

pub async fn create_instruction(
    state: SessionState,
    platform: domain::Platform,
    profile: Option<domain::Profile>,
    request: AgenticInstructionCreateRequest,
) -> RouterResponse<AgenticInstructionCreateResponse> {
    super::ensure_enabled(&state, platform.get_processor().get_account()).await?;
    validate_instruction(&request)?;
    let profile_id = profile
        .map(|profile| profile.get_id().clone())
        .or_else(|| {
            request
                .mandates
                .first()
                .map(|mandate| mandate.profile_id.clone())
        })
        .ok_or(errors::ApiErrorResponse::InvalidRequestData {
            message: "agentic_invalid_instruction: an instruction needs at least one mandate"
                .to_string(),
        })?;
    let mut purchases = Vec::with_capacity(request.mandates.len());
    for agentic_mandate in request.mandates {
        let store = state
            .accounts_store
            .find_business_profile_by_merchant_id_profile_id(
                platform.get_processor().get_key_store(),
                platform.get_processor().get_account().get_id(),
                &agentic_mandate.profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: agentic_mandate.profile_id.get_string_repr().to_owned(),
            })?;
        purchases.push(Purchase {
            id: agentic_mandate.reference_id,
            amount: transformers::major_amount(agentic_mandate.amount, agentic_mandate.currency)
                .switch()?,
            currency: agentic_mandate.currency,
            merchant: store_merchant_data(&store)?.into(),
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
        platform.get_processor().get_account().get_id(),
        &profile_id,
        &request.customer_id,
        &request.payment_method_id,
    )
    .await?;

    let session_id = common_utils::generate_id(
        consts::ID_LENGTH,
        consts::AGENTIC_INSTRUCTION_SESSION_ID_PREFIX,
    );
    let callback_url =
        AgenticInstructionCallbackRoute::redirect_response_url(&state.base_url, &session_id);
    let setup = AgenticTokenizationClient::new(&state, platform.get_processor().get_account())?
        .setup_instruction(
            &state,
            InstructionSetupRequest {
                customer_id: request.customer_id.clone(),
                card_reference,
                purchase_type: request.purchase_type.into(),
                return_url: callback_url.url().peek().clone(),
                consumer_prompt: request.consumer_prompt,
                purchases,
            },
        )
        .await
        .switch()
        .attach_printable("Failed to set up the agentic instruction")?;
    let mandates = setup
        .mandates
        .into_iter()
        .map(|mandate| AgenticMandateResponse {
            mandate_id: mandate.mandate_id,
            reference_id: mandate.purchase_id,
        })
        .collect();

    callback_url
        .persist(
            &state,
            platform.get_processor().get_account().get_id(),
            setup.expires_in,
        )
        .await
        .attach_printable("Failed to store the agentic instruction callback token")?;
    store_instruction_session(
        &state,
        &session_id,
        &AgenticInstructionSession {
            merchant_id: platform.get_provider().get_account().get_id().clone(),
            processor_merchant_id: platform.get_processor().get_account().get_id().clone(),
            profile_id,
            customer_id: request.customer_id,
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
            mandates,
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
    processor_merchant_id: id_type::MerchantId,
    session_id: String,
) -> RouterResponse<()> {
    let session = find_instruction_session(&state, &session_id).await?;
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(
            &processor_merchant_id,
            &state.store.get_master_key().to_vec().into(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&processor_merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    let status = get_instruction_session_status(&state, &merchant_account, &session)
        .await
        .map(|(status, _)| status)
        .unwrap_or_else(|error| {
            logger::error!(
                ?error,
                "Failed to get the agentic instruction session's status"
            );
            enums::AgenticSessionStatus::RequiresCustomerAction
        });

    let profile = state
        .accounts_store
        .find_business_profile_by_merchant_id_profile_id(
            &key_store,
            &processor_merchant_id,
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
    platform: domain::Platform,
    session_id: String,
) -> RouterResponse<AgenticInstructionSessionResponse> {
    let session = find_instruction_session(&state, &session_id).await?;
    let merchant_account = platform.get_processor().get_account();
    when(
        &session.processor_merchant_id != merchant_account.get_id(),
        || {
            Err(report!(errors::ApiErrorResponse::GenericNotFoundError {
                message: "agentic instruction session does not exist or has expired".to_string(),
            }))
        },
    )?;
    let (status, error_message) =
        get_instruction_session_status(&state, merchant_account, &session).await?;

    Ok(services::ApplicationResponse::Json(
        AgenticInstructionSessionResponse {
            session_id,
            status,
            instruction_id: session.instruction_id,
            error_message,
        },
    ))
}

pub async fn cancel_instruction(
    state: SessionState,
    platform: domain::Platform,
    request: AgenticInstructionCancelRequest,
) -> RouterResponse<AgenticInstructionCancelResponse> {
    let cancelled = AgenticTokenizationClient::new(&state, platform.get_processor().get_account())?
        .cancel_instruction(&state, request.customer_id, request.instruction_id.clone())
        .await
        .switch()
        .attach_printable("Failed to cancel the agentic instruction")?;
    let status = match cancelled.status {
        InstructionCancelStatus::Cancelled => enums::AgenticSessionStatus::Revoked,
        InstructionCancelStatus::Unknown => enums::AgenticSessionStatus::RequiresCustomerAction,
    };

    Ok(services::ApplicationResponse::Json(
        AgenticInstructionCancelResponse {
            instruction_id: request.instruction_id,
            status,
        },
    ))
}

/// The store a mandate is paid at, as its profile describes it: the profile's name, the site of
/// its return URL, its business country and its category code
pub fn store_merchant_data(profile: &domain::Profile) -> RouterResult<MerchantData> {
    let missing = |field: &str| {
        report!(errors::ApiErrorResponse::PreconditionFailed {
            message: format!(
                "The profile {} needs a {field} for agentic payments",
                profile.get_id().get_string_repr()
            ),
        })
    };
    let url = profile
        .return_url
        .as_deref()
        .and_then(|return_url| url::Url::parse(return_url).ok())
        .and_then(|return_url| url::Url::parse(&return_url.origin().ascii_serialization()).ok())
        .ok_or_else(|| missing("return_url"))?;
    let country = profile
        .merchant_business_country
        .ok_or_else(|| missing("merchant_business_country"))?;

    Ok(MerchantData {
        name: profile.profile_name.clone(),
        url: Url::wrap(url),
        country: Some(country),
        category_code: profile.merchant_category_code.clone(),
    })
}

/// Checks the instruction
fn validate_instruction(request: &AgenticInstructionCreateRequest) -> RouterResult<()> {
    let currency = request
        .mandates
        .first()
        .map(|mandate| mandate.currency)
        .ok_or(errors::ApiErrorResponse::InvalidRequestData {
            message: "agentic_invalid_instruction: an instruction needs at least one mandate"
                .to_string(),
        })?;
    when(
        request.mandates.len() > consts::MAX_MANDATES_PER_AGENTIC_INSTRUCTION,
        || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: format!(
                    "agentic_invalid_instruction: an instruction has at most {} mandates",
                    consts::MAX_MANDATES_PER_AGENTIC_INSTRUCTION
                ),
            }))
        },
    )?;
    let mut reference_ids: Vec<String> = Vec::with_capacity(request.mandates.len());
    for mandate in &request.mandates {
        let reference_id = mandate.reference_id.clone();
        when(reference_id.is_empty(), || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: "agentic_invalid_instruction: every mandate needs a reference_id"
                    .to_string(),
            }))
        })?;
        when(mandate.currency != currency, || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: format!("agentic_invalid_instruction: mandate {reference_id}: every mandate needs the same currency"),
            }))
        })?;
        when(mandate.amount <= MinorUnit::zero(), || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: format!(
                    "agentic_invalid_instruction: mandate {reference_id}: the amount must be above 0"
                ),
            }))
        })?;
        when(reference_ids.contains(&reference_id), || {
            Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: format!("agentic_invalid_instruction: the reference_id {reference_id} is used more than once"),
            }))
        })?;
        reference_ids.push(reference_id);
    }
    Ok(())
}

/// The card's reference with the agentic tokenization service, read from the payment methods
/// service once the payment method is the customer's agentic card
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

    payment_method
        .network_token_requestor_reference_id
        .filter(|_| is_customers_card && is_agentic_card)
        .ok_or_else(|| {
            report!(errors::ApiErrorResponse::PreconditionFailed {
                message: "agentic_card_not_enrolled: the payment method isn't the customer's card enrolled for agentic payments".to_string(),
            })
        })
}

/// Where the session stands. The agentic tokenization service keeps a session for 15 minutes,
/// and lists an instruction once the customer approves it
async fn get_instruction_session_status(
    state: &SessionState,
    merchant_account: &domain::MerchantAccount,
    session: &AgenticInstructionSession,
) -> RouterResult<(enums::AgenticSessionStatus, Option<String>)> {
    let client = AgenticTokenizationClient::new(state, merchant_account)?;
    let session_status = client
        .session_status(state, session.tokenization_session_id.clone())
        .await
        .switch()
        .attach_printable("Failed to get the agentic instruction session's status")?;
    match session_status {
        Some(session_status) => {
            let status = match session_status.status {
                SessionStatus::ActionRequired | SessionStatus::Unknown => {
                    enums::AgenticSessionStatus::RequiresCustomerAction
                }
                SessionStatus::Approved => enums::AgenticSessionStatus::Approved,
                SessionStatus::Cancelled => enums::AgenticSessionStatus::Closed,
                SessionStatus::Enrolled | SessionStatus::Failed => {
                    enums::AgenticSessionStatus::Failed
                }
            };
            Ok((status, session_status.error_message))
        }
        None => {
            let instruction = client
                .instruction_status(
                    state,
                    session.instruction_id.clone(),
                    session.customer_id.clone(),
                )
                .await
                .switch()
                .attach_printable("Failed to get the agentic instruction")?;
            let status = match instruction.map(|instruction| instruction.status) {
                None | Some(InstructionStatus::Expired) => enums::AgenticSessionStatus::Expired,
                Some(InstructionStatus::Cancelled) => enums::AgenticSessionStatus::Revoked,
                Some(InstructionStatus::Active | InstructionStatus::Completed) => {
                    enums::AgenticSessionStatus::Approved
                }
                Some(InstructionStatus::Unknown) => {
                    enums::AgenticSessionStatus::RequiresCustomerAction
                }
            };
            Ok((status, None))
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
