//! What the account updater did to the card a retry was made with, read from the mandate data the
//! payment returned.

use std::collections::HashMap;

use api_models::revenue_recovery_data_backfill::AccountUpdateHistoryRecord;
use common_utils::{date_time, errors::CustomResult, id_type};
use hyperswitch_domain_models::mandates;
use router_env::logger;

use super::{PaymentProcessorTokenDetails, PaymentProcessorTokenStatus, RedisTokenManager};
use crate::{db::errors, SessionState};

pub async fn handle_account_updater_token_update(
    state: &SessionState,
    customer_id: &str,
    scheduled_token: &PaymentProcessorTokenStatus,
    mandate_data: Option<mandates::MandateIds>,
    payment_attempt_id: &id_type::GlobalAttemptId,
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

pub enum AccountUpdaterAction {
    TokenUpdate(String, mandates::UpdatedMandateDetails),
    ExpiryUpdate(mandates::UpdatedMandateDetails),
    ExistingToken,
    NoAction,
}

impl AccountUpdaterAction {
    pub async fn handle_account_updater_action(
        &self,
        state: &SessionState,
        customer_id: &str,
        scheduled_token: &PaymentProcessorTokenStatus,
        attempt_id: &id_type::GlobalAttemptId,
    ) -> CustomResult<(), errors::StorageError> {
        match self {
            Self::TokenUpdate(new_token, updated_mandate_details) => {
                logger::info!("Handling TokenUpdate action with new token");
                // Implement token update logic here using additional_card_info if needed

                let mut updated_token = scheduled_token.clone();
                updated_token.is_active = Some(false);
                updated_token.modified_at = Some(date_time::now());
                // The upsert adds the retry history to the stored one, which already holds it
                updated_token.daily_retry_history = HashMap::new();

                RedisTokenManager::upsert_payment_processor_token(
                    state,
                    customer_id,
                    updated_token,
                    None,
                )
                .await?;

                logger::info!("Successfully deactivated old token.");

                let card_bin_info = crate::core::webhooks::recovery_incoming::get_card_bin_info(
                    state,
                    updated_mandate_details.card_isin.as_deref(),
                )
                .await;

                let new_token = PaymentProcessorTokenStatus {
                    payment_processor_token_details: PaymentProcessorTokenDetails {
                        payment_processor_token: new_token.to_owned(),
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
                            scheduled_token
                                .payment_processor_token_details
                                .card_network
                                .clone()
                        }),
                        card_isin: updated_mandate_details.card_isin.clone(),
                    },
                    inserted_by_attempt_id: attempt_id.to_owned(),
                    error_code: None,
                    daily_retry_history: HashMap::new(),
                    scheduled_at: None,
                    is_hard_decline: Some(false),
                    modified_at: Some(date_time::now()),
                    is_active: Some(true),
                    account_update_history: Some(vec![AccountUpdateHistoryRecord {
                        old_token: scheduled_token
                            .payment_processor_token_details
                            .payment_processor_token
                            .clone(),
                        new_token: new_token.to_owned(),
                        updated_at: date_time::now(),
                        old_token_info: Some(api_models::payments::AdditionalCardInfo::from(
                            &scheduled_token.payment_processor_token_details,
                        )),
                        new_token_info: Some(api_models::payments::AdditionalCardInfo::from(
                            updated_mandate_details,
                        )),
                    }]),
                    decision_threshold: None,
                    last_transaction_details: None,
                };

                RedisTokenManager::upsert_payment_processor_token(
                    state,
                    customer_id,
                    new_token,
                    None,
                )
                .await?;
                logger::info!("Successfully updated token with new token information.")
            }
            Self::ExpiryUpdate(updated_mandate_details) => {
                logger::info!("Handling ExpiryUpdate action");
                // Implement expiry update logic here using additional_card_info

                let mut updated_token = scheduled_token.clone();
                updated_token.payment_processor_token_details.expiry_month =
                    updated_mandate_details.card_exp_month.clone();
                updated_token.payment_processor_token_details.expiry_year =
                    updated_mandate_details.card_exp_year.clone();
                if updated_mandate_details.card_network.is_some() {
                    updated_token.payment_processor_token_details.card_network =
                        updated_mandate_details.card_network.clone();
                }
                updated_token.payment_processor_token_details.card_isin =
                    updated_mandate_details.card_isin.clone();
                updated_token.modified_at = Some(date_time::now());
                // The upsert adds the retry history to the stored one, which already holds it
                updated_token.daily_retry_history = HashMap::new();
                updated_token
                    .account_update_history
                    .get_or_insert_with(Vec::new)
                    .push(AccountUpdateHistoryRecord {
                        old_token: scheduled_token
                            .payment_processor_token_details
                            .payment_processor_token
                            .clone(),
                        new_token: updated_token
                            .payment_processor_token_details
                            .payment_processor_token
                            .clone(),
                        updated_at: date_time::now(),
                        old_token_info: Some(api_models::payments::AdditionalCardInfo::from(
                            &scheduled_token.payment_processor_token_details,
                        )),
                        new_token_info: Some(api_models::payments::AdditionalCardInfo::from(
                            &updated_token.payment_processor_token_details,
                        )),
                    });

                RedisTokenManager::upsert_payment_processor_token(
                    state,
                    customer_id,
                    updated_token,
                    None,
                )
                .await?;

                logger::info!("Successfully updated token expiry information.")
            }
            Self::ExistingToken => {
                logger::info!("Handling ExistingToken action - no changes needed");
                // No action needed for existing token
            }
            Self::NoAction => {
                logger::info!("No action to be taken for NoAction case");
                // No action needed
            }
        };

        Ok(())
    }
}
