//! Raw Redis access for the data-backfill admin APIs. They carry no merchant id, so they read and
//! write the customer's Redis keys directly.

use std::collections::HashMap;

use api_models::revenue_recovery_data_backfill::{
    self, AccountUpdateHistoryRecord, RedisKeyType, ScheduledAtUpdate, UpdateTokenStatusRequest,
};
use common_utils::{date_time, errors::CustomResult};
use error_stack::ResultExt;
use hyperswitch_masking::ExposeInterface;
use router_env::{instrument, logger, tracing};
use time::PrimitiveDateTime;

use super::{customer_lock, redis_store, RedisTokenManager};
use crate::{
    core::errors::{self as api_errors, RouterResult},
    db::errors,
    SessionState,
};

/// Get Redis key data for revenue recovery
#[instrument(skip_all)]
pub async fn read_raw_customer_keys(
    state: &SessionState,
    connector_customer_id: &str,
    key_type: &RedisKeyType,
) -> CustomResult<(bool, i64, Option<serde_json::Value>), errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;

    let redis_key = match key_type {
        RedisKeyType::Status => {
            customer_lock::get_connector_customer_lock_key(connector_customer_id)
        }
        RedisKeyType::Tokens => {
            redis_store::get_connector_customer_tokens_key(connector_customer_id)
        }
    };

    // Get TTL
    let ttl = redis_conn
        .get_ttl(&redis_key.clone().into())
        .await
        .map_err(|error| {
            tracing::error!(operation = "get_ttl", err = ?error);
            errors::StorageError::RedisError(errors::RedisError::GetHashFieldFailed.into())
        })?;

    // Get data based on key type and determine existence
    let (key_exists, data) = match key_type {
        RedisKeyType::Status => match redis_conn.get_key::<String>(&redis_key.into()).await {
            Ok(status_value) => (true, serde_json::Value::String(status_value)),
            Err(error) => {
                tracing::error!(operation = "get_status_key", err = ?error);
                (
                    false,
                    serde_json::Value::String(format!("Error retrieving status key: {}", error)),
                )
            }
        },
        RedisKeyType::Tokens => {
            match redis_conn
                .get_hash_fields::<HashMap<String, String>>(&redis_key.into())
                .await
            {
                Ok(hash_fields) => {
                    let exists = !hash_fields.is_empty();
                    let data = if exists {
                        serde_json::to_value(hash_fields).unwrap_or(serde_json::Value::Null)
                    } else {
                        serde_json::Value::Object(serde_json::Map::new())
                    };
                    (exists, data)
                }
                Err(error) => {
                    tracing::error!(operation = "get_tokens_hash", err = ?error);
                    (false, serde_json::Value::Null)
                }
            }
        }
    };

    tracing::debug!(
        connector_customer_id = connector_customer_id,
        key_type = ?key_type,
        exists = key_exists,
        ttl = ttl,
        "Retrieved Redis key data"
    );

    Ok((key_exists, ttl, Some(data)))
}

/// Update Redis token with comprehensive card data
#[instrument(skip_all)]
pub async fn backfill_card_from_csv(
    state: &SessionState,
    customer_id: &str,
    token: &str,
    card_data: &revenue_recovery_data_backfill::ComprehensiveCardData,
    cutoff_datetime: Option<PrimitiveDateTime>,
) -> CustomResult<(), errors::StorageError> {
    // Get existing token data
    let mut token_map =
        RedisTokenManager::get_connector_customer_payment_processor_tokens(state, customer_id)
            .await?;

    // Find the token to update
    let existing_token = token_map.get_mut(token).ok_or_else(|| {
        tracing::warn!(
            customer_id = customer_id,
            "Token not found in parsed Redis data - may be corrupted or missing for "
        );
        error_stack::Report::new(errors::StorageError::ValueNotFound(
            "Token not found in Redis".to_string(),
        ))
    })?;

    // Update the token details with new card data
    card_data.card_type.as_ref().map(|card_type| {
        existing_token.payment_processor_token_details.card_type = Some(card_type.clone())
    });

    card_data.card_exp_month.as_ref().map(|exp_month| {
        existing_token.payment_processor_token_details.expiry_month = Some(exp_month.clone())
    });

    card_data.card_exp_year.as_ref().map(|exp_year| {
        existing_token.payment_processor_token_details.expiry_year = Some(exp_year.clone())
    });

    card_data.card_network.as_ref().map(|card_network| {
        existing_token.payment_processor_token_details.card_network = Some(card_network.clone())
    });

    card_data.card_issuer.as_ref().map(|card_issuer| {
        existing_token.payment_processor_token_details.card_issuer = Some(card_issuer.clone())
    });

    // Update daily retry history if provided
    card_data
        .daily_retry_history
        .as_ref()
        .map(|retry_history| existing_token.daily_retry_history = retry_history.clone());

    // If cutoff_datetime is provided and existing scheduled_at < cutoff_datetime, set to None
    // If no scheduled_at value exists, leave it as None
    existing_token.scheduled_at = existing_token
        .scheduled_at
        .and_then(|existing_scheduled_at| {
            cutoff_datetime
                .map(|cutoff| {
                    if existing_scheduled_at < cutoff {
                        tracing::info!(
                            customer_id = customer_id,
                            existing_scheduled_at = %existing_scheduled_at,
                            cutoff_datetime = %cutoff,
                            "Set scheduled_at to None because existing time is before cutoff time"
                        );
                        None
                    } else {
                        Some(existing_scheduled_at)
                    }
                })
                .unwrap_or(Some(existing_scheduled_at)) // No cutoff provided, keep existing value
        });

    existing_token.modified_at = Some(date_time::now());

    // Update account_update_history if provided
    if let Some(history) = &card_data.account_update_history {
        // Convert api_models::AccountUpdateHistoryRecord to storage::AccountUpdateHistoryRecord
        let converted_history: Vec<AccountUpdateHistoryRecord> = history
            .iter()
            .map(|api_record| AccountUpdateHistoryRecord {
                old_token: api_record.old_token.clone(),
                new_token: api_record.new_token.clone(),
                updated_at: api_record.updated_at,
                old_token_info: api_record.old_token_info.clone(),
                new_token_info: api_record.new_token_info.clone(),
            })
            .collect();
        existing_token
            .account_update_history
            .as_mut()
            .map(|data| data.extend(converted_history));
    }

    // Update is_active if provided
    card_data.is_active.map(|is_active| {
        existing_token.is_active = Some(is_active);
    });

    // Save the updated token map back to Redis
    RedisTokenManager::update_or_add_connector_customer_payment_processor_tokens(
        state,
        customer_id,
        token_map,
    )
    .await?;

    tracing::info!(
        customer_id = customer_id,
        "Updated Redis token data with comprehensive card data using struct"
    );

    Ok(())
}

/// Sets the schedule, hard decline and error code an `update-token` request carries on its card,
/// and says which fields it set.
pub async fn update_card_retry_state(
    state: &SessionState,
    request: &UpdateTokenStatusRequest,
) -> RouterResult<Vec<String>> {
    // Get existing token
    let existing_token = RedisTokenManager::get_payment_processor_token_using_token_id(
        state,
        &request.connector_customer_id,
        &request.payment_processor_token.clone().expose(),
    )
    .await
    .change_context(api_errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to retrieve existing token data")?;

    // Check if token exists
    let mut token_status = existing_token.ok_or_else(|| {
        error_stack::Report::new(api_errors::ApiErrorResponse::GenericNotFoundError {
            message: format!(
                "Token '{:?}' not found for connector customer id:- '{}'",
                request.payment_processor_token, request.connector_customer_id
            ),
        })
    })?;

    let mut updated_fields = Vec::new();

    // Handle scheduled_at update
    match request.scheduled_at {
        Some(ScheduledAtUpdate::SetToDateTime(dt)) => {
            // Field provided with datetime - update schedule_at field with datetime
            token_status.scheduled_at = Some(dt);
            updated_fields.push(format!("scheduled_at: {}", dt));
            logger::info!(
                "Set scheduled_at to '{}' for token '{:?}'",
                dt,
                request.payment_processor_token
            );
        }
        Some(ScheduledAtUpdate::SetToNull) => {
            // Field provided with "null" variable - set schedule_at field to null
            token_status.scheduled_at = None;
            updated_fields.push("scheduled_at: set to null".to_string());
            logger::info!(
                "Set scheduled_at to null for token '{:?}'",
                request.payment_processor_token
            );
        }
        None => {
            // Field not provided - we don't update schedule_at field
            logger::debug!("scheduled_at not provided in request - leaving unchanged");
        }
    }

    // Update is_hard_decline field
    request.is_hard_decline.map(|is_hard_decline| {
        token_status.is_hard_decline = Some(is_hard_decline);
        updated_fields.push(format!("is_hard_decline: {}", is_hard_decline));
    });

    // Update error_code field
    request.error_code.as_ref().map(|error_code| {
        token_status.error_code = Some(error_code.clone());
        updated_fields.push(format!("error_code: {}", error_code));
    });

    // Update Redis with modified token
    let mut tokens_map = HashMap::new();
    tokens_map.insert(
        request.payment_processor_token.clone().expose(),
        token_status,
    );

    RedisTokenManager::update_or_add_connector_customer_payment_processor_tokens(
        state,
        &request.connector_customer_id,
        tokens_map,
    )
    .await
    .change_context(api_errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to update token status in Redis")?;

    Ok(updated_fields)
}
