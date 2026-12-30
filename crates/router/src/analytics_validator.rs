use analytics::{enums::AuthInfo, errors::AnalyticsError};
use api_models::analytics::{AnalyticsRequest, MerchantWebhookUrl, ReportRequest};
use common_utils::{errors::CustomResult, id_type, outbound_url::SafeOutboundUrl};
use currency_conversion::types::ExchangeRates;
use error_stack::ResultExt;
use external_services::http_client::outbound_destination;
use router_env::logger;

use crate::core::currency::get_forex_exchange_rates;

/// Reject scope mismatches detectable from authenticated IDs
/// The analytics query's authorization predicates enforce the remaining ownership boundaries.
pub fn validate_analytics_scope(
    auth: &AuthInfo,
    merchant_ids: &[id_type::MerchantId],
    profile_ids: &[id_type::ProfileId],
) -> CustomResult<(), AnalyticsError> {
    let allowed = match auth {
        AuthInfo::OrgLevel { .. } => true,
        AuthInfo::MerchantLevel {
            merchant_ids: allowed_merchants,
            ..
        } => merchant_ids.iter().all(|id| allowed_merchants.contains(id)),
        AuthInfo::ProfileLevel {
            merchant_id,
            profile_ids: allowed_profiles,
            ..
        } => {
            merchant_ids.iter().all(|id| id == merchant_id)
                && profile_ids.iter().all(|id| allowed_profiles.contains(id))
        }
    };
    if !allowed {
        return Err(AnalyticsError::AccessForbiddenError.into());
    }
    Ok(())
}

pub async fn request_validator(
    req_type: AnalyticsRequest,
    state: &crate::routes::SessionState,
) -> CustomResult<Option<ExchangeRates>, AnalyticsError> {
    let forex_enabled = state.conf.analytics.get_inner().get_forex_enabled();
    let require_forex_functionality = req_type.requires_forex_functionality();

    let ex_rates = if forex_enabled && require_forex_functionality {
        logger::info!("Fetching forex exchange rates");
        Some(get_forex_exchange_rates(state.clone()).await?)
    } else {
        None
    };

    Ok(ex_rates)
}

/// Reject a report request whose `return_url` the report must not be sent to.
pub async fn validate_report_request(
    request: &ReportRequest,
    bypass_proxy_hosts: Option<&str>,
) -> CustomResult<(), AnalyticsError> {
    match request.return_url.as_ref() {
        Some(return_url) => validate_return_url(return_url, bypass_proxy_hosts).await,
        None => Ok(()),
    }
}

/// Require HTTPS and a publicly routable destination that is not a proxy bypass host, as the
/// report's download link is posted to this URL from inside the network.
pub async fn validate_return_url(
    return_url: &MerchantWebhookUrl,
    bypass_proxy_hosts: Option<&str>,
) -> CustomResult<(), AnalyticsError> {
    return_url
        .verify_https_scheme()
        .map_err(AnalyticsError::InvalidReturnUrl)?;

    let invalid_destination =
        || AnalyticsError::InvalidReturnUrl("URL must be publicly reachable".to_string());
    let destination = SafeOutboundUrl::from_url(return_url.clone().into_inner())
        .change_context_lazy(invalid_destination)?;
    outbound_destination::validate_destination(&destination, bypass_proxy_hosts)
        .await
        .change_context_lazy(invalid_destination)
}
