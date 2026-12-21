//! What the account updater did to the token a retry was made with, read from the mandate data the
//! payment returned.

use api_models::payments::AdditionalCardInfo;
use common_utils::{errors::CustomResult, id_type};
use hyperswitch_domain_models::mandates;
use router_env::logger;

use super::{PaymentProcessorTokenDetails, PaymentProcessorTokenStatus, TokenEvent};
use crate::{core::webhooks::recovery_incoming::get_card_bin_info, db::errors, SessionState};

/// What the account updater did to `scheduled_token`, the token the retry was made with, as the
/// payment's mandate data tells. `None` when it changed nothing.
pub async fn token_event_for_mandate(
    state: &SessionState,
    customer_id: &str,
    scheduled_token: &PaymentProcessorTokenStatus,
    mandate_data: Option<mandates::MandateIds>,
    payment_attempt_id: &id_type::GlobalAttemptId,
) -> CustomResult<Option<TokenEvent>, errors::StorageError> {
    let account_updater_action =
        handle_account_updater_token_update(customer_id, scheduled_token, mandate_data)?;

    let token_event = match account_updater_action {
        AccountUpdaterAction::TokenUpdate(new_token, updated_mandate_details) => {
            logger::info!("Handling TokenUpdate action with new token");
            let new_token_details =
                get_new_card_details(state, scheduled_token, new_token, &updated_mandate_details)
                    .await;
            Some(TokenEvent::TokenReplaced {
                replaced_token: scheduled_token.clone(),
                new_token_details,
                attempt_id: payment_attempt_id.clone(),
                new_card_info: Box::new(AdditionalCardInfo::from(&updated_mandate_details)),
            })
        }
        AccountUpdaterAction::ExpiryUpdate(updated_mandate_details) => {
            logger::info!("Handling ExpiryUpdate action");
            Some(TokenEvent::ExpiryUpdated {
                card: scheduled_token.clone(),
                updated_mandate_details,
            })
        }
        AccountUpdaterAction::ExistingToken => {
            logger::info!("Handling ExistingToken action - no changes needed");
            None
        }
        AccountUpdaterAction::NoAction => {
            logger::info!("No action to be taken for NoAction case");
            None
        }
    };

    Ok(token_event)
}

fn handle_account_updater_token_update(
    customer_id: &str,
    scheduled_token: &PaymentProcessorTokenStatus,
    mandate_data: Option<mandates::MandateIds>,
) -> CustomResult<AccountUpdaterAction, errors::StorageError> {
    match mandate_data {
        Some(data) => {
            logger::info!(
                customer_id = customer_id,
                "Mandate data provided, proceeding with token update."
            );

            let old_token_id = scheduled_token
                .payment_processor_token_details
                .payment_processor_token
                .clone();

            let account_updater_action =
                determine_account_updater_action_based_on_old_token_and_mandate_data(
                    old_token_id.as_str(),
                    data,
                )?;

            Ok(account_updater_action)
        }
        None => {
            logger::info!(
                customer_id = customer_id,
                "Skipping token update. Since we didn't get any updated mandate data"
            );
            Ok(AccountUpdaterAction::NoAction)
        }
    }
}

fn determine_account_updater_action_based_on_old_token_and_mandate_data(
    old_token: &str,
    mandate_data: mandates::MandateIds,
) -> CustomResult<AccountUpdaterAction, errors::StorageError> {
    let new_token = mandate_data.get_connector_mandate_id();
    let account_updater_action = match new_token {
        Some(new_token) => {
            logger::info!("Found token in mandate data, comparing with old token");
            let is_token_equal = (new_token == old_token);

            logger::info!(
                "Old token and new token comparison result: {}",
                is_token_equal
            );

            if is_token_equal {
                logger::info!("Old token and new token are equal. Checking for expiry update");
                match mandate_data.get_updated_mandate_details_of_connector_mandate_id() {
                    Some(metadata) => {
                        logger::info!("Mandate metadata found for expiry update.");
                        AccountUpdaterAction::ExpiryUpdate(metadata)
                    }
                    None => {
                        logger::info!("No mandate metadata found for expiry update.");
                        AccountUpdaterAction::ExistingToken
                    }
                }
            } else {
                logger::info!("Old token and new token are not equal.");
                match mandate_data.get_updated_mandate_details_of_connector_mandate_id() {
                    Some(metadata) => {
                        logger::info!("Mandate metadata found for token update.");
                        AccountUpdaterAction::TokenUpdate(new_token, metadata)
                    }
                    None => {
                        logger::warn!("No mandate metadata found for token update. No further action is taken");
                        AccountUpdaterAction::NoAction
                    }
                }
            }
        }
        None => {
            logger::warn!("No new token found in mandate data while comparing with old token.");
            AccountUpdaterAction::NoAction
        }
    };

    Ok(account_updater_action)
}

enum AccountUpdaterAction {
    TokenUpdate(String, mandates::UpdatedMandateDetails),
    ExpiryUpdate(mandates::UpdatedMandateDetails),
    ExistingToken,
    NoAction,
}

/// The details of the token that replaced `replaced_token`: its expiry from the mandate, its issuer
/// and funding type from the card info table, and the replaced token's network when the mandate
/// has none
async fn get_new_card_details(
    state: &SessionState,
    replaced_token: &PaymentProcessorTokenStatus,
    new_token: String,
    updated_mandate_details: &mandates::UpdatedMandateDetails,
) -> PaymentProcessorTokenDetails {
    let card_bin_info =
        get_card_bin_info(state, updated_mandate_details.card_isin.as_deref()).await;

    PaymentProcessorTokenDetails {
        payment_processor_token: new_token,
        expiry_month: updated_mandate_details.card_exp_month.clone(),
        expiry_year: updated_mandate_details.card_exp_year.clone(),
        card_issuer: card_bin_info
            .as_ref()
            .and_then(|card_bin_info| card_bin_info.card_issuer.clone()),
        last_four_digits: None,
        card_type: card_bin_info
            .as_ref()
            .and_then(|card_bin_info| card_bin_info.card_type.clone()),
        card_network: updated_mandate_details.card_network.clone().or_else(|| {
            replaced_token
                .payment_processor_token_details
                .card_network
                .clone()
        }),
        card_isin: updated_mandate_details.card_isin.clone(),
    }
}
