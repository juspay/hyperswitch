#[cfg(feature = "olap")]
use common_utils::date_time;
use error_stack::ResultExt;
use router_env::logger;

use crate::{
    consts::{
        DEFAULT_IDLE_SESSION_TIMEOUT_IN_SECS, MIN_IDLE_SESSION_TIMEOUT_IN_SECS,
        USER_IDLE_SESSION_PREFIX,
    },
    core::{
        configs::dimension_state,
        errors::{ApiErrorResponse, RouterResult},
    },
    routes::SessionState,
};
#[cfg(feature = "olap")]
use crate::{
    core::errors::{UserErrors, UserResult},
    utils::user::{end_user_sessions, get_redis_connection_for_global_tenant},
};

fn get_idle_session_key(user_id: &str) -> String {
    format!("{USER_IDLE_SESSION_PREFIX}{user_id}")
}

/// Whether the Dashboard idle session timeout is enabled, read from superposition.
async fn is_idle_session_timeout_enabled(state: &SessionState) -> bool {
    dimension_state::Dimensions::new()
        .get_dashboard_idle_session_timeout_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await
}

/// The idle timeout read from superposition. A value below the minimum is logged as an
/// error and replaced with the default, so that a bad value doesn't sign users out within
/// seconds or fail their requests.
async fn get_idle_session_timeout_in_secs(state: &SessionState) -> i64 {
    let idle_timeout_in_secs = dimension_state::Dimensions::new()
        .get_dashboard_idle_session_timeout_in_secs(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;

    if idle_timeout_in_secs < MIN_IDLE_SESSION_TIMEOUT_IN_SECS {
        logger::error!(
            idle_timeout_in_secs,
            "Dashboard idle session timeout in superposition must be at least \
             {MIN_IDLE_SESSION_TIMEOUT_IN_SECS} seconds, using the default of \
             {DEFAULT_IDLE_SESSION_TIMEOUT_IN_SECS} seconds"
        );
        return i64::from(DEFAULT_IDLE_SESSION_TIMEOUT_IN_SECS);
    }

    i64::from(idle_timeout_in_secs)
}

/// Starts the idle timer of a user who has just signed in, when the idle session timeout
/// is enabled.
#[cfg(feature = "olap")]
pub async fn start_idle_session(state: &SessionState, user_id: &str) -> UserResult<()> {
    if !is_idle_session_timeout_enabled(state).await {
        return Ok(());
    }

    let idle_timeout_in_secs = get_idle_session_timeout_in_secs(state).await;

    get_redis_connection_for_global_tenant(state)?
        .set_key_with_expiry(
            &get_idle_session_key(user_id).as_str().into(),
            date_time::now_unix_timestamp(),
            idle_timeout_in_secs,
        )
        .await
        .change_context(UserErrors::InternalServerError)?;

    logger::info!(
        user_id,
        idle_timeout_in_secs,
        "Dashboard idle session started"
    );
    Ok(())
}

/// When the idle session timeout is enabled, rejects a Dashboard login token once its
/// user's idle timer has run out, signing the user out the way signout does, and restarts
/// the timer otherwise.
pub async fn check_idle_session(state: &SessionState, user_id: &str) -> RouterResult<()> {
    if !is_idle_session_timeout_enabled(state).await {
        return Ok(());
    }

    let idle_timeout_in_secs = get_idle_session_timeout_in_secs(state).await;

    let redis_conn = state
        .global_store
        .get_redis_conn()
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to get redis connection")?;
    let key = get_idle_session_key(user_id);

    let is_session_active = redis_conn
        .exists::<()>(&key.as_str().into())
        .await
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to check the dashboard idle session")?;

    if !is_session_active {
        logger::info!(user_id, "Dashboard session expired due to inactivity");
        #[cfg(feature = "olap")]
        {
            let _ = end_user_sessions(state, user_id)
                .await
                .inspect_err(|error| logger::error!(?error, "Failed to end expired sessions"));
        }
        return Err(ApiErrorResponse::ExpiredJwtToken.into());
    }

    redis_conn
        .set_expiry(&key.as_str().into(), idle_timeout_in_secs)
        .await
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to extend the dashboard idle session")
}
