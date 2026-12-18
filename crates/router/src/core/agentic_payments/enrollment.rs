use std::str::FromStr;

use common_enums::enums;
use common_types::agentic_payments::AgenticEnrollmentSession;
use common_utils::{
    errors::ReportSwitchExt,
    ext_traits::{StringExt, ValueExt},
    fp_utils::when,
    id_type, pii,
};
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::payment_methods::{
    PaymentMethodSession, PaymentMethodsSessionUpdateEnum,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use router_env::logger;
use time::Duration;

use super::{
    client::AgenticTokenizationClient,
    types::{CardDetails, SessionStatus},
};
use crate::{
    core::{
        errors::{self, RouterResponse, RouterResult, StorageErrorExt},
        payment_methods::payment_method_modular_backward_compat_action,
        utils as core_utils,
    },
    routes::SessionState,
    services,
    types::domain,
};

const CALLBACK_TOKEN_EXPIRY: i64 = 4500;
const ENROLLMENT_LOCK_EXPIRY: i64 = 30;
const CALLBACK_KEY_PREFIX: &str = "agentic_enrollment_callback";
const LOCK_KEY_PREFIX: &str = "agentic_enrollment_lock";

fn callback_key(
    session_id: &id_type::GlobalPaymentMethodSessionId,
    callback_token: &str,
) -> String {
    format!(
        "{CALLBACK_KEY_PREFIX}_{}_{callback_token}",
        session_id.get_string_repr()
    )
}

pub async fn start_enrollment(
    state: &SessionState,
    provider: &domain::Provider,
    customer: &domain::Customer,
    session_id: &id_type::GlobalPaymentMethodSessionId,
) -> RouterResult<AgenticEnrollmentSession> {
    let customer_email = customer.email.clone().map(pii::Email::from).ok_or(
        errors::ApiErrorResponse::PreconditionFailed {
            message: "The customer needs an email to enroll a card for agentic payments"
                .to_string(),
        },
    )?;
    let callback_token = common_utils::generate_uuid_v4().to_string();
    state
        .store
        .get_redis_conn()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?
        .serialize_and_set_key_with_expiry(
            &callback_key(session_id, &callback_token).as_str().into(),
            provider.get_account().get_id(),
            CALLBACK_TOKEN_EXPIRY,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to store the agentic enrollment callback token")?;
    let card_add_response = AgenticTokenizationClient::new(state, provider.get_account())?
        .card_add(
            state,
            customer.id.clone(),
            customer_email,
            format!(
                "{}/{}/payment-method-sessions/{}/redirect/token/{callback_token}/response",
                state.base_url,
                state.conf.micro_services.payment_methods_prefix.0,
                session_id.get_string_repr(),
            ),
        )
        .await
        .switch()
        .attach_printable("Failed to start the agentic card enrollment")?;
    Ok(AgenticEnrollmentSession {
        session_id: card_add_response.session_id,
        auth_url: card_add_response.auth_url,
        expires_at: common_utils::date_time::now()
            .saturating_add(Duration::seconds(card_add_response.expires_in)),
        status: enums::AgenticEnrollmentStatus::ActionRequired,
        payment_method_id: None,
    })
}

pub async fn sync_enrollment(
    state: &SessionState,
    provider: &domain::Provider,
    session: PaymentMethodSession,
) -> RouterResult<PaymentMethodSession> {
    match session.agentic_enrollment.clone() {
        Some(enrollment) if enrollment.status == enums::AgenticEnrollmentStatus::ActionRequired => {
            let redis_conn = state
                .store
                .get_redis_conn()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to get redis connection")?;
            let lock_key = format!("{LOCK_KEY_PREFIX}_{}", session.id.get_string_repr());
            match redis_conn
                .set_key_if_not_exists_with_expiry(
                    &lock_key.as_str().into(),
                    "locked",
                    Some(ENROLLMENT_LOCK_EXPIRY),
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to lock the agentic enrollment")?
            {
                redis_interface::SetnxReply::KeySet => {
                    let synced_session =
                        sync_locked_enrollment(state, provider, session, enrollment).await;
                    redis_conn
                        .delete_key(&lock_key.as_str().into())
                        .await
                        .map_err(|error| {
                            logger::error!(?error, "Failed to unlock the agentic enrollment")
                        })
                        .ok();
                    synced_session
                }
                redis_interface::SetnxReply::KeyNotSet => Ok(session),
            }
        }
        _ => Ok(session),
    }
}

async fn sync_locked_enrollment(
    state: &SessionState,
    provider: &domain::Provider,
    session: PaymentMethodSession,
    enrollment: AgenticEnrollmentSession,
) -> RouterResult<PaymentMethodSession> {
    let session_status = AgenticTokenizationClient::new(state, provider.get_account())?
        .session_status(state, enrollment.session_id.clone())
        .await
        .switch()
        .attach_printable("Failed to get the agentic card enrollment's status")?;
    let status = match session_status
        .as_ref()
        .map(|session_status| session_status.status)
    {
        None => enums::AgenticEnrollmentStatus::Expired,
        Some(SessionStatus::ActionRequired | SessionStatus::Unknown) => {
            enums::AgenticEnrollmentStatus::ActionRequired
        }
        Some(SessionStatus::Enrolled) => enums::AgenticEnrollmentStatus::Enrolled,
        Some(SessionStatus::Cancelled) => enums::AgenticEnrollmentStatus::Cancelled,
        Some(SessionStatus::Approved | SessionStatus::Failed) => {
            enums::AgenticEnrollmentStatus::Failed
        }
    };
    let saved_card = session_status.and_then(|session_status| {
        session_status
            .card_reference
            .map(|card_reference| (card_reference, session_status.card_details))
    });
    let payment_method_id = match (enrollment.payment_method_id.clone(), saved_card) {
        (None, Some((card_reference, card_details))) => Some(
            save_card(state, provider, &session, card_reference, card_details)
                .await?
                .get_id()
                .clone(),
        ),
        (payment_method_id, _) => payment_method_id,
    };
    when(
        status == enums::AgenticEnrollmentStatus::Enrolled && payment_method_id.is_none(),
        || {
            Err(report!(errors::ApiErrorResponse::InternalServerError))
                .attach_printable("The agentic card is enrolled but no card_reference was returned")
        },
    )?;
    state
        .store
        .update_payment_method_session(
            provider.get_key_store(),
            &session.id.clone(),
            PaymentMethodsSessionUpdateEnum::UpdateAgenticEnrollment {
                agentic_enrollment: Box::new(AgenticEnrollmentSession {
                    status,
                    payment_method_id,
                    ..enrollment
                }),
            },
            session,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to update payment methods session in db")
}

async fn save_card(
    state: &SessionState,
    provider: &domain::Provider,
    session: &PaymentMethodSession,
    card_reference: Secret<String>,
    card_details: Option<CardDetails>,
) -> RouterResult<domain::PaymentMethod> {
    let customer_id = session
        .customer_id
        .as_ref()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("The agentic enrollment's session has no customer")?;
    let existing_card = state
        .store
        .find_payment_method_by_global_customer_id_merchant_id_status(
            provider.get_key_store(),
            customer_id,
            provider.get_account().get_id(),
            enums::PaymentMethodStatus::Active,
            None,
            provider.get_account().storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to find payment methods for the customer")?
        .into_iter()
        .find(|card| {
            card.network_token_requestor == Some(enums::NetworkTokenRequestor::Agentic)
                && card.network_token_requestor_reference_id.as_deref()
                    == Some(card_reference.peek().as_str())
        });
    match existing_card {
        Some(card) => Ok(card),
        None => {
            insert_card(
                state,
                provider,
                session,
                customer_id,
                card_reference,
                card_details,
            )
            .await
        }
    }
}

async fn insert_card(
    state: &SessionState,
    provider: &domain::Provider,
    session: &PaymentMethodSession,
    customer_id: &id_type::GlobalCustomerId,
    card_reference: Secret<String>,
    card_details: Option<CardDetails>,
) -> RouterResult<domain::PaymentMethod> {
    let card = card_details.unwrap_or_default();
    let card_isin = card
        .card_isin
        .as_deref()
        .and_then(|card_isin| card_isin.get(..6));
    let card_info = match card_isin {
        Some(card_isin) => state
            .store
            .get_card_info(card_isin)
            .await
            .map_err(|error| logger::warn!(card_info_error = ?error))
            .ok()
            .flatten(),
        None => None,
    };
    let card_type = card
        .card_type
        .or(card_info.as_ref().and_then(|info| info.card_type.clone()));
    let payment_method_data = core_utils::create_encrypted_data(
        &state.into(),
        provider.get_key_store(),
        domain::payment_method_data::PaymentMethodsData::Card(
            domain::payment_method_data::CardDetailsPaymentMethod {
                last4_digits: card.card_last_four,
                issuer_country: card_info
                    .as_ref()
                    .and_then(|info| info.card_issuing_country.clone()),
                expiry_month: card.card_exp_month,
                expiry_year: card.card_exp_year,
                nick_name: None,
                card_holder_name: card.name_on_card,
                card_isin: card_isin.map(str::to_owned),
                card_issuer: card_info.as_ref().and_then(|info| info.card_issuer.clone()),
                card_network: card
                    .card_brand
                    .as_deref()
                    .and_then(|card_brand| enums::CardNetwork::from_str(card_brand).ok())
                    .or(card_info
                        .as_ref()
                        .and_then(|info| info.card_network.clone())),
                card_type: card_type.clone(),
                card_subtype: card_info
                    .as_ref()
                    .and_then(|info| info.card_subtype.clone()),
                card_segment_type: card_info.as_ref().and_then(|info| {
                    info.card_segment_type
                        .as_deref()
                        .and_then(|segment| enums::CardSegmentType::from_str(segment).ok())
                }),
                funding_source: card_info.as_ref().and_then(|info| info.funding_source),
                saved_to_locker: false,
            },
        ),
        common_utils::type_name!(diesel_models::payment_method::PaymentMethod),
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Unable to encrypt payment method data")?
    .deserialize_inner_value(|value| value.parse_value("PaymentMethodsData"))
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Unable to parse payment method data")?;
    let now = common_utils::date_time::now();

    state
        .store
        .insert_payment_method(
            provider.get_key_store(),
            domain::PaymentMethod {
                customer_id: Some(customer_id.clone()),
                merchant_id: provider.get_account().get_id().clone(),
                id: id_type::GlobalPaymentMethodId::generate(&state.conf.cell_information.id),
                locker_id: None,
                payment_method_type: Some(enums::PaymentMethod::Card),
                payment_method_subtype: card_type.as_deref().and_then(|card_type| {
                    enums::PaymentMethodType::from_str(&card_type.to_lowercase()).ok()
                }),
                payment_method_data: Some(payment_method_data),
                connector_mandate_details: None,
                customer_acceptance: None,
                client_secret: None,
                status: enums::PaymentMethodStatus::Active,
                network_transaction_id: None,
                network_transaction_link_id: None,
                created_at: now,
                last_modified: now,
                last_used_at: now,
                payment_method_billing_address: session.billing.clone(),
                updated_by: None,
                version: common_types::consts::API_VERSION,
                locker_fingerprint_id: None,
                network_token_locker_id: None,
                network_token_payment_method_data: None,
                network_token_requestor_reference_id: Some(card_reference.expose()),
                network_token_requestor: Some(enums::NetworkTokenRequestor::Agentic),
                external_vault_source: None,
                external_vault_token_data: None,
                vault_type: None,
                created_by: None,
                last_modified_by: None,
                customer_details: None,
                network_tokenization_data: None,
                auxiliary_fingerprint_id: None,
                compatibility_updated_at: None,
            },
            provider.get_account().storage_scheme,
            Some(payment_method_modular_backward_compat_action(
                state,
                provider.get_account().get_org_id(),
            )),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to insert payment method in db")
}

pub async fn customer_return(
    state: SessionState,
    session_id: id_type::GlobalPaymentMethodSessionId,
    callback_token: String,
) -> RouterResponse<()> {
    let merchant_id: id_type::MerchantId = state
        .store
        .get_redis_conn()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?
        .consume_key(&callback_key(&session_id, &callback_token).as_str().into())
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)?
        .ok_or(errors::ApiErrorResponse::Unauthorized)?
        .parse_struct("MerchantId")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let key_store = state
        .accounts_store
        .get_merchant_key_store_by_merchant_id(
            &merchant_id,
            &state.store.get_master_key().to_vec().into(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    let merchant_account = state
        .accounts_store
        .find_merchant_account_by_merchant_id(&merchant_id, &key_store)
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;
    let platform = domain::Platform::new(
        merchant_account.clone(),
        key_store.clone(),
        merchant_account,
        key_store,
        None,
    );
    let session = state
        .store
        .get_payment_methods_session(platform.get_provider().get_key_store(), &session_id)
        .await
        .to_not_found_response(errors::ApiErrorResponse::GenericNotFoundError {
            message: "payment methods session does not exist or has expired".to_string(),
        })?;
    let session = sync_enrollment(&state, platform.get_provider(), session.clone())
        .await
        .unwrap_or_else(|error| {
            logger::error!(?error, "Failed to sync the agentic enrollment");
            session
        });
    let enrollment = session
        .agentic_enrollment
        .as_ref()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("The payment methods session has no agentic enrollment")?;
    let return_url = session
        .return_url
        .clone()
        .ok_or(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("The payment methods session has no return_url")?
        .add_query_params(("id", session.id.get_string_repr()))
        .add_query_params(("status", &enrollment.status.to_string()))
        .into_inner();

    Ok(services::ApplicationResponse::JsonForRedirection(
        api_models::payments::RedirectionResponse {
            return_url_with_query_params: return_url.to_string().into(),
        },
    ))
}
