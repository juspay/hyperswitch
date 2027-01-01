//! Uses the decrypted wallet's exact eight-digit BIN to determine issuer country.

use std::{future::Future, str::FromStr};

use api_models::payments::{
    ApplepayCombinedSessionTokenData, GooglePayWalletDetails, GpaySessionTokenData,
};
use common_enums::{Country, CountryAlpha2, PaymentMethodType, TransactionType};
use common_utils::{ext_traits::OptionExt, id_type::MerchantConnectorAccountId};
use euclid::backend::inputs::{BackendInput, IssuerDataInput};
use hyperswitch_domain_models::{
    payment_method_data::{EligibilityPaymentMethodData, PaymentMethodData, WalletData},
    routing::{PaymentRoutingInfo, PreRoutingConnectorChoice},
};

use super::utils;
use crate::{
    core::{
        payments::{
            check_apple_pay_metadata, decrypt_apple_pay_wallet_for_eligibility,
            decrypt_google_pay_wallet_for_eligibility,
            helpers::{get_merchant_connector_account, MerchantConnectorAccountType},
            OperationSessionGetters, WalletConfirmRouting,
        },
        routing::{helpers::get_merchant_default_config, PaymentsDslInput},
    },
    logger,
    types::{api, domain},
    SessionState,
};

pub(in crate::core::payments) async fn route_wallet_confirmation<F, D>(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment_data: &D,
    wallet_type: PaymentMethodType,
    routing: &WalletConfirmRouting<'_>,
) -> Option<Vec<api::ConnectorData>>
where
    F: Clone,
    D: OperationSessionGetters<F> + Sync,
{
    if !state.conf.open_router.static_routing_enabled {
        return override_skipped(wallet_type, "static_routing_disabled");
    }
    if !routing
        .dimensions
        .with_payment_method_type(wallet_type)
        .get_session_override(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await
    {
        return override_skipped(wallet_type, "session_override_disabled");
    }
    if !utils::is_decision_engine_routing_effective(state, routing.dimensions).await {
        return override_skipped(wallet_type, "decision_engine_not_effective");
    }

    let payment = PaymentsDslInput::new(
        payment_data.get_setup_mandate(),
        payment_data.get_payment_attempt(),
        payment_data.get_payment_intent(),
        payment_data.get_payment_method_data(),
        payment_data.get_address(),
        payment_data.get_recurring_details(),
        payment_data.get_currency(),
    );
    let Ok(mut input) = super::make_dsl_input(&payment) else {
        return override_skipped(wallet_type, "dsl_input_unavailable");
    };
    enrich_wallet_issuer_country(state, processor, business_profile, &payment, &mut input).await;
    let Some(issuer_country) = input.issuer_data.as_ref().and_then(|issuer| issuer.country) else {
        return override_skipped(wallet_type, "issuer_country_unavailable");
    };

    let profile_id = business_profile.get_id();
    let key_store = processor.get_key_store();
    let Ok(fallback_config) = get_merchant_default_config(
        state.store.as_ref(),
        profile_id.get_string_repr(),
        &TransactionType::Payment,
    )
    .await
    else {
        return override_skipped(wallet_type, "fallback_config_unavailable");
    };
    let Ok(accounts) =
        super::get_active_merchant_connector_accounts(state, key_store, profile_id).await
    else {
        return override_skipped(wallet_type, "active_connector_accounts_unavailable");
    };
    // Filter by eligibility first: resolving decrypt capability can load an account from the
    // database, so only pay that cost for connectors the cgraph keeps.
    let Ok(routable_candidates) = super::perform_cgraph_filtering(
        state,
        key_store,
        fallback_config,
        input.clone(),
        routing.eligible_connectors,
        profile_id,
        &TransactionType::Payment,
        &accounts.get_ids(),
        business_profile.get_auto_fallback_capture_method(),
    )
    .await
    else {
        return override_skipped(wallet_type, "eligibility_filtering_failed");
    };
    if routable_candidates.is_empty() {
        return override_skipped(wallet_type, "every_candidate_filtered_out");
    }
    let routable_connectors = routable_candidates.len();
    let mut candidates = Vec::new();
    for choice in routable_candidates {
        let connector_name = choice.connector.to_string();
        let Some(account) = accounts.iter().find(|account| {
            choice.merchant_connector_id.as_ref() == Some(&account.merchant_connector_id)
                && account.connector_name == connector_name
        }) else {
            continue;
        };
        let supports_decrypted_token = match wallet_type {
            PaymentMethodType::ApplePay => {
                apple_pay_accepts_decrypted_token(
                    state,
                    processor,
                    business_profile,
                    account,
                    routing.merchant_connector_account,
                )
                .await
            }
            PaymentMethodType::GooglePay => {
                google_pay_accepts_decrypted_token(
                    state,
                    processor,
                    account,
                    routing.merchant_connector_account,
                )
                .await
            }
            _ => false,
        };
        if supports_decrypted_token {
            candidates.push(choice);
        }
    }
    if candidates.is_empty() {
        return override_skipped(wallet_type, "no_connector_accepts_decrypted_token");
    }
    let decrypt_capable_connectors = candidates.len();
    let payment_id = payment
        .payment_attempt
        .payment_id
        .get_string_repr()
        .to_owned();
    let Ok(static_request) = utils::build_static_routing_request_for_hybrid(
        profile_id.get_string_repr().to_owned(),
        payment_id.clone(),
        input,
        candidates.clone(),
    ) else {
        return override_skipped(wallet_type, "static_routing_request_unavailable");
    };
    let mut outcome = match utils::decision_engine_hybrid_routing(
        state,
        business_profile,
        payment_id,
        utils::HybridRoutingRequest {
            static_routing_request: Some(static_request),
            dynamic_routing_request: None,
        },
        Vec::new(),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            logger::warn!(
                ?error,
                "Wallet confirm routing failed, keeping the session connector"
            );
            return override_skipped(wallet_type, "decision_engine_call_failed");
        }
    };
    if outcome.connectors.len() == 1 {
        outcome.connectors.extend(candidates.iter().cloned());
    }
    let mut choices = outcome.connectors.into_iter();
    let Some(selected) = choices.next() else {
        return override_skipped(wallet_type, "decision_engine_returned_no_connector");
    };
    if !outcome.first_connector_matches_static_rule {
        return override_skipped(wallet_type, "first_connector_does_not_match_static_rule");
    }
    if !candidates.contains(&selected) {
        return override_skipped(wallet_type, "selected_connector_is_not_a_candidate");
    }

    let session_connector_id = routing
        .merchant_connector_account
        .and_then(|account| account.get_mca_id());
    logger::info!(
        wallet_type = ?wallet_type,
        issuer_country = ?issuer_country,
        routable_connectors,
        decrypt_capable_connectors,
        routing_approach = %outcome.routing_approach,
        selected_connector = %selected.connector,
        selected_merchant_connector_id = ?selected.merchant_connector_id,
        session_merchant_connector_id = ?session_connector_id,
        session_connector_replaced =
            session_connector_id.as_ref() != selected.merchant_connector_id.as_ref(),
        "Wallet confirm routing override applied"
    );

    let Ok(selected) = api::ConnectorData::get_connector_by_name(
        &state.conf.connectors,
        &selected.connector.to_string(),
        api::GetToken::Connector,
        selected.merchant_connector_id,
    ) else {
        return override_skipped(wallet_type, "connector_data_unavailable");
    };
    let mut connectors = vec![selected];
    for choice in choices {
        if !candidates.contains(&choice)
            || connectors
                .iter()
                .any(|connector| connector.merchant_connector_id == choice.merchant_connector_id)
        {
            continue;
        }
        if let Ok(connector) = api::ConnectorData::get_connector_by_name(
            &state.conf.connectors,
            &choice.connector.to_string(),
            api::GetToken::Connector,
            choice.merchant_connector_id,
        ) {
            connectors.push(connector);
        }
    }
    Some(connectors)
}

/// Records why a wallet confirm did not override, one line per confirm, so an operator can
/// tell a disabled flag from an empty candidate set without shipping a new build.
fn override_skipped<T>(wallet_type: PaymentMethodType, reason: &'static str) -> Option<T> {
    logger::info!(
        wallet_type = ?wallet_type,
        reason = reason,
        "Wallet confirm routing override skipped"
    );
    None
}

/// Apple Pay processing certificates live either inline in the connector metadata or in a linked
/// certificate resource on the account. Metadata alone cannot see the linked resource, so fall
/// back to the same resolution the decryption itself performs.
async fn apple_pay_accepts_decrypted_token(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    account: &domain::MerchantConnectorAccountWithoutEncrypted,
    resolved_account: Option<&MerchantConnectorAccountType>,
) -> bool {
    let Ok(metadata) = account
        .get_metadata()
        .parse_value::<ApplepayCombinedSessionTokenData>("ApplepayCombinedSessionTokenData")
    else {
        // No Apple Pay metadata: the account cannot take a decrypted token, and there is nothing
        // to resolve, so skip it before loading anything.
        return false;
    };
    let combined = metadata.apple_pay_combined;
    if combined.apple_pay_accepts_decrypted_token() {
        return true;
    }
    if !combined.may_decrypt_via_linked_certificate() {
        // The account routes decryption to the connector (or declares no processing config); a
        // certificate linked on the profile or merchant must not reclassify it, so do not load it.
        return false;
    }
    // Linked certificates are only readable from a database-backed account.
    let resolved_account = resolved_account.filter(|resolved| match resolved {
        MerchantConnectorAccountType::DbVal(resolved) => {
            resolved.merchant_connector_id == account.merchant_connector_id
                && resolved.connector_name == account.connector_name
                && resolved.profile_id == account.profile_id
        }
        MerchantConnectorAccountType::CacheVal(_) => false,
    });
    let apple_pay_flow = match resolved_account {
        Some(resolved_account) => {
            check_apple_pay_metadata(state, Some(resolved_account), business_profile, processor)
                .await
        }
        None => {
            let resolved_account = get_merchant_connector_account(
                state,
                processor,
                None,
                &account.profile_id,
                &account.connector_name,
                Some(&account.merchant_connector_id),
            )
            .await
            .ok();
            check_apple_pay_metadata(
                state,
                resolved_account.as_ref(),
                business_profile,
                processor,
            )
            .await
        }
    };
    matches!(
        apple_pay_flow,
        Some(domain::ApplePayFlow::DecryptAtApplication(_))
    )
}

async fn google_pay_accepts_decrypted_token(
    state: &SessionState,
    processor: &domain::Processor,
    account: &domain::MerchantConnectorAccountWithoutEncrypted,
    resolved_account: Option<&MerchantConnectorAccountType>,
) -> bool {
    let metadata = account
        .get_metadata()
        .parse_value::<GpaySessionTokenData>("GpaySessionTokenData")
        .ok()
        .map(|metadata| metadata.google_pay)
        .unwrap_or_default();
    if metadata.google_pay_accepts_decrypted_token(None) {
        return true;
    }
    let wallet_details = match resolved_account {
        Some(MerchantConnectorAccountType::DbVal(resolved))
            if resolved.merchant_connector_id == account.merchant_connector_id
                && resolved.connector_name == account.connector_name
                && resolved.profile_id == account.profile_id =>
        {
            resolved.get_connector_wallets_details()
        }
        _ => get_merchant_connector_account(
            state,
            processor,
            None,
            &account.profile_id,
            &account.connector_name,
            Some(&account.merchant_connector_id),
        )
        .await
        .ok()
        .and_then(|account| account.get_connector_wallets_details()),
    };
    let wallet_details = wallet_details
        .parse_value::<GooglePayWalletDetails>("GooglePayWalletDetails")
        .ok();
    metadata.google_pay_accepts_decrypted_token(wallet_details.as_ref())
}

/// Best effort: unavailable wallet keys, decryption failures, and missing BIN records must
/// not make a payment fail. The normal connector-specific decryption flow still owns errors.
/// The encrypted payment data is not replaced or persisted by this routing-only lookup.
pub(crate) async fn enrich_wallet_issuer_country(
    state: &SessionState,
    processor: &domain::Processor,
    business_profile: &domain::Profile,
    payment: &PaymentsDslInput<'_>,
    input: &mut BackendInput,
) {
    let issuer_country = input.issuer_data.as_ref().and_then(|issuer| issuer.country);
    if let (None, Some(PaymentMethodData::Wallet(wallet))) =
        (issuer_country, payment.payment_method_data)
    {
        let method_type = match wallet {
            WalletData::ApplePay(_) => Some(PaymentMethodType::ApplePay),
            WalletData::GooglePay(_) => Some(PaymentMethodType::GooglePay),
            _ => None,
        };

        // A session token's issuing MCA identifies the wallet keys. Never select an arbitrary
        // connector's keys before routing, and never use billing country as issuer country.
        let mca_id = method_type
            .filter(|_| wallet_bin(wallet).is_none())
            .and_then(|method_type| {
                payment
                    .payment_attempt
                    .straight_through_algorithm
                    .as_ref()
                    .and_then(|value| {
                        serde_json::from_value::<PaymentRoutingInfo>(value.clone()).ok()
                    })
                    .and_then(|info| wallet_session_mca(info, method_type))
            });
        let decrypted = if let Some(mca_id) = mca_id {
            let result = match wallet {
                WalletData::ApplePay(data) => {
                    decrypt_apple_pay_wallet_for_eligibility(
                        state,
                        processor,
                        business_profile,
                        &mca_id,
                        data,
                    )
                    .await
                }
                WalletData::GooglePay(data) => {
                    decrypt_google_pay_wallet_for_eligibility(state, processor, &mca_id, data).await
                }
                _ => Ok(None),
            };
            match result {
                Ok(Some(EligibilityPaymentMethodData::Wallet(wallet))) => Some(wallet),
                Ok(_) => None,
                Err(_) => {
                    logger::warn!("Wallet issuer-country enrichment could not decrypt the session token; continuing without issuer country");
                    None
                }
            }
        } else {
            None
        };
        let wallet = decrypted.as_ref().unwrap_or(wallet);
        enrich_input_from_wallet(input, wallet, |bin| async move {
            state
                .store
                .get_card_info(&bin)
                .await
                .map(|record| record.and_then(|record| record.country_code))
        })
        .await;
    }
}

fn wallet_session_mca(
    info: PaymentRoutingInfo,
    method_type: PaymentMethodType,
) -> Option<MerchantConnectorAccountId> {
    let choice = info.pre_routing_results?.remove(&method_type)?;
    match choice {
        PreRoutingConnectorChoice::Single(choice) => choice.merchant_connector_id,
        // Matches the session connector selection used by wallet eligibility/decryption.
        PreRoutingConnectorChoice::Multiple(choices) => {
            choices.into_iter().next()?.merchant_connector_id
        }
    }
}

fn wallet_bin(wallet: &WalletData) -> Option<String> {
    match wallet {
        WalletData::ApplePay(data) => data
            .payment_data
            .get_decrypted_apple_pay_payment_data_optional()
            .map(|data| {
                data.application_primary_account_number
                    .get_extended_card_bin()
            }),
        WalletData::GooglePay(data) => data
            .tokenization_data
            .get_decrypted_google_pay_payment_data_optional()
            .map(|data| {
                data.application_primary_account_number
                    .get_extended_card_bin()
            }),
        _ => None,
    }
}

async fn enrich_input_from_wallet<F, Fut, E>(
    input: &mut BackendInput,
    wallet: &WalletData,
    lookup: F,
) where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<Option<String>, E>>,
{
    if input
        .issuer_data
        .as_ref()
        .and_then(|issuer| issuer.country)
        .is_none()
    {
        if let Some(bin) = wallet_bin(wallet) {
            let country = match lookup(bin).await {
                Ok(Some(code)) => CountryAlpha2::from_str(&code.trim().to_ascii_uppercase())
                    .ok()
                    .map(Country::from_alpha2),
                Ok(None) => None,
                Err(_) => {
                    logger::warn!(
                        "Wallet issuer-country BIN lookup failed; continuing without issuer country"
                    );
                    None
                }
            };
            if let Some(country) = country {
                input
                    .issuer_data
                    .get_or_insert(IssuerDataInput {
                        name: None,
                        country: None,
                    })
                    .country = Some(country);
            }
        }
    }
}
