use std::collections::HashMap;

use api_models::routing::RoutableConnectorChoice;
use common_utils::id_type::MerchantConnectorAccountId;
use error_stack::ResultExt;
use hyperswitch_masking::{PeekInterface, Secret};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

use crate::{
    core::errors::{ApiErrorResponse, RouterResult},
    routes::SessionState,
    types::domain,
};

#[derive(Clone, Copy)]
struct MaintenanceWindow {
    start: OffsetDateTime,
    end: OffsetDateTime,
}

impl MaintenanceWindow {
    fn from_metadata(metadata: Option<&Secret<serde_json::Value>>) -> RouterResult<Option<Self>> {
        let Some(window) =
            metadata.and_then(|metadata| metadata.peek().get("scheduled_maintenance"))
        else {
            return Ok(None);
        };

        let parse = |field| {
            window
                .get(field)
                .and_then(serde_json::Value::as_str)
                .and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
                .filter(|value| value.offset() == UtcOffset::UTC)
        };

        match (parse("start"), parse("end")) {
            (Some(start), Some(end)) if start < end => Ok(Some(Self { start, end })),
            _ => Err(ApiErrorResponse::InvalidDataFormat {
                field_name: "metadata.scheduled_maintenance".into(),
                expected_format: "UTC RFC 3339 start and end timestamps with start before end"
                    .to_owned(),
            }
            .into()),
        }
    }

    fn is_active(self, now: OffsetDateTime) -> bool {
        self.start <= now && now < self.end
    }
}

#[cfg(feature = "olap")]
pub(crate) fn validate_config(metadata: Option<&Secret<serde_json::Value>>) -> RouterResult<()> {
    MaintenanceWindow::from_metadata(metadata).map(|_| ())
}

pub(in crate::core::payments) async fn filter_default_connectors(
    state: &SessionState,
    processor: &domain::Processor,
    profile: &domain::Profile,
    candidates: &mut Vec<RoutableConnectorChoice>,
) -> RouterResult<()> {
    if candidates.is_empty() {
        return Err(ApiErrorResponse::IncorrectPaymentMethodConfiguration.into());
    }

    let now = OffsetDateTime::now_utc();
    let accounts = state
        .accounts_store
        .list_merchant_connector_accounts_without_encrypted_including_disabled_by_merchant_id_profile_id(
            processor.get_account().get_id(),
            profile.get_id(),
        )
        .await
        .change_context(ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to load connector account maintenance configuration")?;

    let mut windows = HashMap::new();
    let mut unpinned_accounts = HashMap::new();
    for candidate in candidates.iter() {
        let account_id = match &candidate.merchant_connector_id {
            Some(id) => id.clone(),
            None => {
                let name = candidate.connector.to_string();
                if unpinned_accounts.contains_key(&name) {
                    continue;
                }
                // Legacy name-only choices must use the same account lookup as payment execution.
                if !accounts.iter().any(|account| {
                    account.connector_name == name
                        && account.metadata.as_ref().is_some_and(|metadata| {
                            metadata.peek().get("scheduled_maintenance").is_some()
                        })
                }) {
                    continue;
                }
                let account = state
                    .accounts_store
                    .find_merchant_connector_account_by_profile_id_connector_name(
                        profile.get_id(),
                        &name,
                        processor.get_key_store(),
                    )
                    .await
                    .change_context(ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to resolve connector account for maintenance")?;
                let account_id = account.get_id();
                unpinned_accounts.insert(name, account_id.clone());
                account_id
            }
        };

        if let Some(account) = accounts
            .iter()
            .find(|account| account.get_id() == account_id)
        {
            if let Some(window) = MaintenanceWindow::from_metadata(account.metadata.as_ref())? {
                windows.insert(account_id, window);
            }
        }
    }

    retain_available(candidates, now, |candidate| {
        let id = match &candidate.merchant_connector_id {
            Some(id) => id,
            None => unpinned_accounts.get(&candidate.connector.to_string())?,
        };
        windows.get(id).map(|window| (id.clone(), *window))
    })
}

fn retain_available(
    candidates: &mut Vec<RoutableConnectorChoice>,
    now: OffsetDateTime,
    mut lookup: impl FnMut(
        &RoutableConnectorChoice,
    ) -> Option<(MerchantConnectorAccountId, MaintenanceWindow)>,
) -> RouterResult<()> {
    candidates.retain(|candidate| {
        if let Some((account_id, window)) = lookup(candidate) {
            if window.is_active(now) {
                router_env::logger::info!(
                    connector = %candidate.connector,
                    merchant_connector_account_id = %account_id.get_string_repr(),
                    reason = "scheduled_maintenance",
                    start = %window.start,
                    end = %window.end,
                    "Skipping connector account during scheduled maintenance"
                );
                return false;
            }
        }
        true
    });

    if candidates.is_empty() {
        return Err(ApiErrorResponse::IncorrectPaymentMethodConfiguration.into());
    }
    Ok(())
}

#[cfg(all(test, feature = "dummy_connector"))]
mod tests {
    use serde_json::json;
    use time::macros::datetime;

    use super::*;
    use crate::core::payments::routing::{
        restrict_to_allowed_connectors, ConnectorList, ConnectorListSource,
    };

    fn profile_order() -> Vec<RoutableConnectorChoice> {
        serde_json::from_value(json!([
            {"connector": "phonypay", "merchant_connector_id": "mca_phonypay"},
            {"connector": "fauxpay", "merchant_connector_id": "mca_fauxpay"}
        ]))
        .unwrap()
    }

    fn filter_at(
        mut candidates: Vec<RoutableConnectorChoice>,
        now: OffsetDateTime,
        both_in_maintenance: bool,
    ) -> RouterResult<Vec<String>> {
        let metadata = Secret::new(json!({
            "scheduled_maintenance": {
                "start": "2030-01-01T01:00:00Z",
                "end": "2030-01-01T02:00:00Z"
            }
        }));
        let window = MaintenanceWindow::from_metadata(Some(&metadata))
            .unwrap()
            .unwrap();
        retain_available(&mut candidates, now, |candidate| {
            let id = candidate.merchant_connector_id.as_ref()?;
            (id.get_string_repr() == "mca_phonypay" || both_in_maintenance)
                .then(|| (id.clone(), window))
        })?;
        Ok(candidates
            .iter()
            .map(|candidate| candidate.connector.to_string())
            .collect())
    }

    #[test]
    fn before_window_preserves_default_order() {
        let order = filter_at(profile_order(), datetime!(2030-01-01 00:59:59 UTC), false).unwrap();
        assert_eq!(order, ["phonypay", "fauxpay"]);
    }

    #[test]
    fn exact_start_skips_phonypay() {
        let order = filter_at(profile_order(), datetime!(2030-01-01 01:00 UTC), false).unwrap();
        assert_eq!(order, ["fauxpay"]);
    }

    #[test]
    fn exact_end_restores_phonypay() {
        let order = filter_at(profile_order(), datetime!(2030-01-01 02:00 UTC), false).unwrap();
        assert_eq!(order, ["phonypay", "fauxpay"]);
    }

    #[test]
    fn all_candidates_in_maintenance_returns_no_eligible_connector() {
        let error = filter_at(profile_order(), datetime!(2030-01-01 01:30 UTC), true).unwrap_err();
        assert!(matches!(
            error.current_context(),
            ApiErrorResponse::IncorrectPaymentMethodConfiguration
        ));
    }

    #[test]
    fn rule_without_eligible_candidates_switches_to_default_maintenance() {
        let rule_result = ConnectorList {
            connectors: Vec::new(),
            source: ConnectorListSource::Routed,
        };
        let selection = rule_result.with_eligibility_fallback(profile_order());

        assert!(selection.should_apply_maintenance(true, false));
        let order =
            filter_at(selection.connectors, datetime!(2030-01-01 01:00 UTC), false).unwrap();
        assert_eq!(order, ["fauxpay"]);
    }

    #[test]
    fn surviving_rule_and_out_of_scope_defaults_do_not_apply_maintenance() {
        let primary = profile_order().into_iter().take(1).collect();
        let selection = ConnectorList {
            connectors: primary,
            source: ConnectorListSource::Routed,
        }
        .with_eligibility_fallback(profile_order());
        assert_eq!(selection.connectors, profile_order());
        assert!(!selection.should_apply_maintenance(true, false));

        let default = ConnectorList::profile_default(profile_order());
        assert!(!default.should_apply_maintenance(false, false));
        assert!(!default.should_apply_maintenance(true, true));
    }

    #[test]
    fn dsl_fallback_cannot_select_fauxpay_when_only_phonypay_is_allowed() {
        let mut candidates = profile_order();
        let allowed = [candidates[0].connector];
        restrict_to_allowed_connectors(&mut candidates, Some(&allowed));

        let error = filter_at(candidates, datetime!(2030-01-01 01:00 UTC), false).unwrap_err();
        assert!(matches!(
            error.current_context(),
            ApiErrorResponse::IncorrectPaymentMethodConfiguration
        ));
    }
}
