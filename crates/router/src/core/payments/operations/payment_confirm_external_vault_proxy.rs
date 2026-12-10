use std::{marker::PhantomData, str::FromStr};

use api_models::{enums::FrmSuggestion, payments::PaymentsRequest};
use async_trait::async_trait;
use common_enums;
use common_utils::ext_traits::{Encode, ValueExt};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    mandates::MandateTransactionType,
    payment_methods::{PaymentMethodWithRawData, VaultPaymentMethodData},
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use router_env::instrument;

use super::{BoxedOperation, Domain, GetTracker, Operation, UpdateTracker, ValidateRequest};
use crate::{
    core::{
        authentication as authentication_core,
        configs::dimension_state,
        errors::{self, CustomResult, RouterResult, StorageErrorExt},
        payment_methods::{transformers as pm_transformers, transformers::PaymentMethodFetchData},
        payments::{
            helpers, operations, read_external_vault_alias_from_temp_locker, CustomerDetails,
            OperationSessionSetters, PaymentAddress, PaymentData,
        },
        utils as core_utils,
    },
    routes::{app::ReqState, SessionState},
    services,
    types::{
        api::{self, ConnectorCallType, PaymentIdTypeExt},
        domain,
        storage::{self, enums as storage_enums},
    },
    utils::OptionExt,
};

#[derive(Debug, Clone, Copy)]
pub struct PaymentExternalVaultProxyConfirm;

/// The inline vault wallet (`vault_data_wallet`) on the request, if any.
pub(crate) fn get_proxy_wallet_data(
    request: &PaymentsRequest,
) -> Option<&api_models::payments::ProxyWalletData> {
    match request
        .payment_method_data
        .as_ref()
        .and_then(|pmd| pmd.payment_method_data.as_ref())
    {
        Some(api_models::payments::PaymentMethodData::ProxyWallet(wallet)) => Some(wallet),
        _ => None,
    }
}

/// Rejects a `vault_data_wallet` request whose payment method fields contradict the wallet, or
/// whose network token fields are empty, before anything is stored.
pub(crate) fn validate_proxy_wallet_request(request: &PaymentsRequest) -> RouterResult<()> {
    let Some(wallet) = get_proxy_wallet_data(request) else {
        return Ok(());
    };
    let invalid = |message: String| -> RouterResult<()> {
        Err(errors::ApiErrorResponse::InvalidRequestData { message }.into())
    };
    if request.recurring_details.is_some() {
        return invalid("recurring_details cannot be combined with vault_data_wallet".into());
    }
    if request
        .payment_method
        .is_some_and(|payment_method| payment_method != common_enums::PaymentMethod::Wallet)
    {
        return invalid("payment_method must be wallet for vault_data_wallet".into());
    }
    if request
        .payment_method_type
        .is_some_and(|payment_method_type| payment_method_type != wallet.get_payment_method_type())
    {
        return invalid("payment_method_type must match the vault_data_wallet wallet".into());
    }
    if let api_models::payments::ProxyWalletData::ApplePay(apple_pay) = wallet {
        if apple_pay
            .transaction_identifier
            .as_deref()
            .is_some_and(str::is_empty)
        {
            return invalid("vault_data_wallet.transaction_identifier must not be empty".into());
        }
    }
    let network_token = wallet.get_network_token();
    match [
        (
            "application_primary_account_number",
            &network_token.application_primary_account_number,
        ),
        ("expiry_month", &network_token.expiry_month),
        ("expiry_year", &network_token.expiry_year),
        ("cryptogram", &network_token.cryptogram),
    ]
    .into_iter()
    .chain(network_token.eci.as_ref().map(|eci| ("eci", eci)))
    .find(|(_, value)| value.peek().is_empty())
    {
        Some((field_name, _)) => {
            invalid(format!("vault_data_wallet.{field_name} must not be empty"))
        }
        None => Ok(()),
    }
}

/// The Hyperswitch vault fills every `vault_data_wallet` placeholder from one retrieval token
/// (`payment_method_token`), so a payment it proxies must carry that same token in every field. A
/// proxy vault such as VGS takes a separate alias per field.
pub(crate) fn validate_proxy_wallet_vault_tokens(
    external_vault_pmd: Option<
        &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    >,
    external_vault_merchant_connector_account: &helpers::MerchantConnectorAccountType,
) -> RouterResult<()> {
    let Some(
        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Wallet(
            wallet,
        ),
    ) = external_vault_pmd
    else {
        return Ok(());
    };
    let is_hyperswitch_vault = external_vault_merchant_connector_account
        .get_connector_name()
        .and_then(|connector_name| {
            api_models::enums::VaultConnectors::try_from(connector_name).ok()
        })
        .is_some_and(|vault_connector| {
            matches!(
                vault_connector,
                api_models::enums::VaultConnectors::HyperswitchVault
            )
        });
    let token = wallet.application_primary_account_number.peek();
    let is_single_token = [
        &wallet.expiry_month,
        &wallet.expiry_year,
        &wallet.cryptogram,
    ]
    .into_iter()
    .chain(wallet.eci.as_ref())
    .all(|field_token| field_token.peek() == token);
    if is_hyperswitch_vault && !is_single_token {
        return Err(errors::ApiErrorResponse::InvalidRequestData {
            message: "vault_data_wallet fields must all carry the same payment_method_token for the Hyperswitch vault".into(),
        }
        .into());
    }
    Ok(())
}

/// Masked wallet details (last4, network, type) recorded on the attempt for a `vault_data_wallet`
/// payment, from the request's display data; `None` for every other request.
pub(crate) fn get_proxy_wallet_additional_payment_data(
    request: &PaymentsRequest,
) -> Option<api_models::payments::AdditionalPaymentData> {
    let wallet = get_proxy_wallet_data(request)?;
    helpers::get_wallet_additional_payment_data(
        wallet.get_wallet_info(),
        Some(wallet.get_payment_method_type()),
    )
}

/// Derives the external vault payment method data for the proxy flow, from an inline
/// `ProxyCard`, a saved `VaultCardTokenData` resolved via the modular PM service, or an inline
/// `ProxyWallet`. Shared by `PaymentExternalVaultProxyConfirm::get_trackers` and
/// `PaymentCreate::get_trackers` so both populate `PaymentData::external_vault_pmd` identically.
pub(crate) fn build_external_vault_payment_method_data(
    request: &PaymentsRequest,
    payment_method_wrapper: Option<&PaymentMethodWithRawData>,
) -> RouterResult<
    Option<hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData>,
> {
    // An MIT driven by `recurring_details` carries no `payment_method_data`: the card sits in the
    // external vault behind an alias and authorizes on the network transaction ID.
    let recurring_details_external_vault_pmd = || {
        request
            .recurring_details
            .clone()
            .map(hyperswitch_domain_models::payment_method_data::RecurringDetails::from)
            .and_then(|recurring_details| {
                recurring_details.get_mandate_reference_id_and_external_vault_pmd_for_proxy_flow()
            })
            .map(|(_mandate_reference_id, external_vault_pmd)| external_vault_pmd)
    };

    let external_vault_pmd = match request
        .payment_method_data
        .as_ref()
        .and_then(|pmd| pmd.payment_method_data.as_ref())
    {
        Some(api_models::payments::PaymentMethodData::ProxyCard(card)) => Some(
            hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Card(
                Box::new(
                    hyperswitch_domain_models::payment_method_data::ExternalVaultCard::from(
                        (**card).clone(),
                    ),
                ),
            ),
        ),
        Some(api_models::payments::PaymentMethodData::VaultCardTokenData(token_data)) => {
            match payment_method_wrapper
                .and_then(|wrapper| wrapper.vault_payment_method_token_data.as_ref())
            {
                Some(VaultPaymentMethodData::VaultCardData(vault_card)) => {
                    // Card expiry is carried on the vault tokens and the CVC on the request.
                    // Both are required to authorize through the external vault proxy, so error
                    // out explicitly rather than forwarding empty strings that fail downstream
                    // connector validation.
                    let card_exp_month = vault_card
                        .card_exp_month
                        .clone()
                        .get_required_value("card_exp_month")?;
                    let card_exp_year = vault_card
                        .card_exp_year
                        .clone()
                        .get_required_value("card_exp_year")?;
                    let card_cvc = token_data.card_cvc.clone().get_required_value("card_cvc")?;

                    Some(
                        hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Card(
                            Box::new(hyperswitch_domain_models::payment_method_data::ExternalVaultCard {
                                card_number: vault_card.card_number.clone(),
                                card_exp_month,
                                card_exp_year,
                                card_cvc,
                                bin_number: None,
                                last_four: None,
                                card_issuer: None,
                                card_network: None,
                                card_type: None,
                                card_issuing_country: None,
                                bank_code: None,
                                nick_name: None,
                                card_holder_name: token_data.card_holder_name.clone(),
                                co_badged_card_data: None,
                            }),
                        ),
                    )
                }
                None => recurring_details_external_vault_pmd(),
            }
        }
        Some(api_models::payments::PaymentMethodData::ProxyWallet(wallet)) => {
            let wallet_info = wallet.get_wallet_info();
            let card_network = wallet_info.card_network.as_deref().and_then(|network| {
                common_enums::CardNetwork::from_str(network)
                    .inspect_err(|err| {
                        router_env::logger::warn!(?err, "unrecognized vault wallet card network")
                    })
                    .ok()
            });
            let (wallet_type, transaction_identifier) = match wallet.as_ref() {
                api_models::payments::ProxyWalletData::ApplePay(apple_pay) => (
                    common_types::payments::TokenSource::ApplePay,
                    apple_pay.transaction_identifier.clone(),
                ),
                api_models::payments::ProxyWalletData::GooglePay(_) => {
                    (common_types::payments::TokenSource::GooglePay, None)
                }
            };
            let network_token = wallet.get_network_token().clone();
            Some(
                hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Wallet(
                    Box::new(hyperswitch_domain_models::payment_method_data::ExternalVaultWallet {
                        wallet_type,
                        application_primary_account_number: network_token
                            .application_primary_account_number,
                        expiry_month: network_token.expiry_month,
                        expiry_year: network_token.expiry_year,
                        cryptogram: network_token.cryptogram,
                        eci: network_token.eci,
                        card_network,
                        last4: wallet_info.last4,
                        transaction_identifier,
                    }),
                ),
            )
        }
        _ => recurring_details_external_vault_pmd(),
    };

    Ok(external_vault_pmd)
}

impl<F: Send + Clone + Sync> Operation<F, PaymentsRequest> for PaymentExternalVaultProxyConfirm {
    type Data = PaymentData<F>;
    fn to_validate_request(
        &self,
    ) -> RouterResult<&(dyn ValidateRequest<F, PaymentsRequest, Self::Data> + Send + Sync)> {
        Ok(self)
    }
    fn to_get_tracker(
        &self,
    ) -> RouterResult<&(dyn GetTracker<F, Self::Data, PaymentsRequest> + Send + Sync)> {
        Ok(self)
    }
    fn to_domain(&self) -> RouterResult<&dyn Domain<F, PaymentsRequest, Self::Data>> {
        Ok(self)
    }
    fn to_update_tracker(
        &self,
    ) -> RouterResult<&(dyn UpdateTracker<F, Self::Data, PaymentsRequest> + Send + Sync)> {
        Ok(self)
    }
}

impl<F: Send + Clone + Sync> Operation<F, PaymentsRequest> for &PaymentExternalVaultProxyConfirm {
    type Data = PaymentData<F>;
    fn to_validate_request(
        &self,
    ) -> RouterResult<&(dyn ValidateRequest<F, PaymentsRequest, Self::Data> + Send + Sync)> {
        Ok(*self)
    }
    fn to_get_tracker(
        &self,
    ) -> RouterResult<&(dyn GetTracker<F, Self::Data, PaymentsRequest> + Send + Sync)> {
        Ok(*self)
    }
    fn to_domain(&self) -> RouterResult<&dyn Domain<F, PaymentsRequest, Self::Data>> {
        Ok(*self)
    }
    fn to_update_tracker(
        &self,
    ) -> RouterResult<&(dyn UpdateTracker<F, Self::Data, PaymentsRequest> + Send + Sync)> {
        Ok(*self)
    }
}

type ExternalVaultProxyOperation<'b, F> = BoxedOperation<'b, F, PaymentsRequest, PaymentData<F>>;

#[async_trait]
impl<F: Send + Clone + Sync> GetTracker<F, PaymentData<F>, PaymentsRequest>
    for PaymentExternalVaultProxyConfirm
{
    #[instrument(skip_all)]
    async fn get_trackers<'a>(
        &'a self,
        state: &'a SessionState,
        payment_id: &api::PaymentIdType,
        request: &PaymentsRequest,
        platform: &domain::Platform,
        _auth_flow: services::AuthFlow,
        _flow_kind: operations::PaymentFlowKind,
        header_payload: &hyperswitch_domain_models::payments::HeaderPayload,
        payment_method_fetch_data: PaymentMethodFetchData,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
        payment_pre_fetched_info: Option<operations::PaymentPreFetchedInformation>,
        profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
    ) -> RouterResult<operations::GetTrackerResponse<'a, F, PaymentsRequest, PaymentData<F>>> {
        let db = &*state.store;
        let payment_method_wrapper = payment_method_fetch_data.payment_method_with_raw_data;
        let processor_merchant_id = platform.get_processor().get_processor_merchant_id();
        let storage_scheme = platform.get_processor().get_storage_scheme();

        let payment_id = payment_id
            .get_payment_intent_id()
            .change_context(errors::ApiErrorResponse::PaymentNotFound)?;

        let (prefetched_intent, prefetched_attempt) = match payment_pre_fetched_info {
            Some(info) => (Some(info.payment_intent), Some(info.payment_attempt)),
            None => (None, None),
        };
        let payment_intent = match prefetched_intent.or(payment_method_fetch_data.payment_intent) {
            Some(payment_intent) => {
                helpers::validate_payment_profile(
                    profile_id_from_auth_layer,
                    payment_intent.profile_id.as_ref(),
                )?;
                payment_intent
            }
            None => helpers::find_payment_intent(
                db,
                &payment_id,
                &processor_merchant_id,
                platform.get_processor().get_key_store(),
                storage_scheme,
                profile_id_from_auth_layer,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };

        if [
            Some(common_enums::PaymentSource::Webhook),
            Some(common_enums::PaymentSource::ExternalAuthenticator),
        ]
        .contains(&header_payload.payment_confirm_source)
        {
            helpers::validate_payment_status_against_not_allowed_statuses(
                payment_intent.status,
                &[
                    storage_enums::IntentStatus::Cancelled,
                    storage_enums::IntentStatus::Succeeded,
                    storage_enums::IntentStatus::Processing,
                    storage_enums::IntentStatus::RequiresCapture,
                    storage_enums::IntentStatus::RequiresMerchantAction,
                ],
                "external_vault_proxy_confirm",
            )?;
        } else {
            helpers::validate_payment_status_against_not_allowed_statuses(
                payment_intent.status,
                &[
                    storage_enums::IntentStatus::Cancelled,
                    storage_enums::IntentStatus::Succeeded,
                    storage_enums::IntentStatus::Processing,
                    storage_enums::IntentStatus::RequiresCapture,
                    storage_enums::IntentStatus::RequiresMerchantAction,
                    storage_enums::IntentStatus::RequiresCustomerAction,
                ],
                "external_vault_proxy_confirm",
            )?;
        }

        let active_payment_attempt = match prefetched_attempt {
            Some(attempt) => attempt,
            None => db
                .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                    &payment_intent.payment_id,
                    &processor_merchant_id,
                    payment_intent.active_attempt.get_id().as_str(),
                    storage_scheme,
                    platform.get_processor().get_key_store(),
                )
                .await
                .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };

        // The vault card arm of a fallback follows an earlier attempt on the same intent, so it
        // needs its own attempt or that attempt's decline is overwritten. Only that case: a 3DS
        // resume reaches this operation with its authentication on the active attempt, and a new
        // attempt would drop `authentication_id` and authorize without the 3DS result.
        let needs_new_attempt =
            request
                .recurring_details
                .as_ref()
                .is_some_and(|recurring_details| {
                    matches!(
                    recurring_details,
                    api_models::mandates::RecurringDetails::NetworkTransactionIdAndVaultCardDetails(
                        _
                    )
                )
                })
                && active_payment_attempt.status.is_terminal_status();

        let (payment_intent, mut payment_attempt) = match needs_new_attempt {
            true => {
                let previous_connector = active_payment_attempt.connector.clone();
                let previous_account_information =
                    active_payment_attempt.account_information.clone();
                let previous_merchant_connector_id =
                    active_payment_attempt.merchant_connector_id.clone();

                let (payment_intent, mut payment_attempt) = Box::pin(
                    helpers::AttemptType::New.modify_payment_intent_and_payment_attempt(
                        request,
                        payment_intent,
                        active_payment_attempt,
                        state,
                        platform.get_processor().get_key_store(),
                        storage_scheme,
                    ),
                )
                .await?;

                // The manual retry helper clears both, but the network transaction ID was issued
                // by the connector that declined, so the fallback has to stay on it.
                payment_attempt.connector = previous_connector;
                payment_attempt.account_information = previous_account_information;
                payment_attempt.merchant_connector_id = previous_merchant_connector_id;

                (payment_intent, payment_attempt)
            }
            false => (payment_intent, active_payment_attempt),
        };

        let currency = payment_attempt.currency.get_required_value("currency")?;
        let amount = payment_attempt.get_total_amount().into();

        let shipping_address = helpers::get_address_by_id(
            state,
            payment_intent.shipping_address_id.clone(),
            platform.get_processor().get_key_store(),
            &payment_intent.payment_id,
            &processor_merchant_id,
            storage_scheme.inner(),
        )
        .await?;

        let billing_address = helpers::get_address_by_id(
            state,
            payment_intent.billing_address_id.clone(),
            platform.get_processor().get_key_store(),
            &payment_intent.payment_id,
            &processor_merchant_id,
            storage_scheme.inner(),
        )
        .await?;

        let payment_method_billing = helpers::get_address_by_id(
            state,
            payment_attempt.payment_method_billing_address_id.clone(),
            platform.get_processor().get_key_store(),
            &payment_intent.payment_id,
            &processor_merchant_id,
            storage_scheme.inner(),
        )
        .await?;

        let profile_id = payment_intent
            .profile_id
            .as_ref()
            .get_required_value("profile_id")
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("'profile_id' not set in payment intent")?;

        let business_profile = state
            .accounts_store
            .find_business_profile_by_profile_id(
                platform.get_processor().get_key_store(),
                profile_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                id: profile_id.get_string_repr().to_owned(),
            })?;

        let customer_details = CustomerDetails {
            customer_id: payment_intent.customer_id.clone(),
            ..CustomerDetails::default()
        };

        // The external vault proxy flow is non-PCI. Derive the external vault payment method data:
        //  - `VaultDataCard`: inline vault card data carried directly on the confirm request.
        //  - `VaultCardTokenData`: a saved card referenced by `payment_token`; its vault tokens
        //    were retrieved from the modular PM service in `fetch_payment_method` (available here
        //    as `payment_method_wrapper.vault_payment_method_token_data`). We combine those tokens
        //    with the CVC / card holder name supplied on the request.
        let external_vault_pmd = match build_external_vault_payment_method_data(
            request,
            payment_method_wrapper.as_ref(),
        )? {
            Some(pmd) => Some(pmd),
            // A resume confirm carries only `payment_token`, not fresh `payment_method_data` —
            // resolve the same alias the AReq step already used.
            None => match request.payment_token.as_ref() {
                Some(payment_token) => Some(
                    read_external_vault_alias_from_temp_locker(
                        state,
                        payment_token,
                        platform.get_processor().get_key_store(),
                    )
                    .await?,
                ),
                None => None,
            },
        };

        // `payment_method` / `payment_method_type` are optional on the confirm request but required
        // for the external vault proxy flow so the routing engine can match connectors. When the
        // request omits them, fall back to the stored payment method fetched from the modular PM
        // service (`payment_method_wrapper`).
        let proxy_wallet = get_proxy_wallet_data(request);
        let payment_method = request
            .payment_method
            .or_else(|| {
                payment_method_wrapper
                    .as_ref()
                    .and_then(|wrapper| wrapper.payment_method.payment_method)
            })
            .or_else(|| proxy_wallet.map(|_| common_enums::PaymentMethod::Wallet))
            .get_required_value("payment_method")?;
        let payment_method_subtype = request
            .payment_method_type
            .or_else(|| {
                payment_method_wrapper
                    .as_ref()
                    .and_then(|wrapper| wrapper.payment_method.payment_method_type)
            })
            .or_else(|| proxy_wallet.map(|wallet| wallet.get_payment_method_type()))
            .get_required_value("payment_method_type")?;

        payment_attempt.payment_method = Some(payment_method);
        payment_attempt.payment_method_type = Some(payment_method_subtype);

        // A vault wallet converts to no domain payment method data; record its masked display
        // details from the request instead.
        if let Some(additional_pm_data) = get_proxy_wallet_additional_payment_data(request) {
            payment_attempt.payment_method_data = Some(
                Encode::encode_to_value(&additional_pm_data)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to encode vault wallet additional pm data")?,
            );
        }

        payment_attempt.browser_info = request
            .browser_info
            .clone()
            .or(payment_attempt.browser_info.clone())
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "browser_info".into(),
            })?;

        let payment_method_info = payment_method_wrapper.map(|w| w.payment_method);

        payment_attempt.customer_acceptance = request
            .customer_acceptance
            .clone()
            .map(|customer_acceptance| customer_acceptance.encode_to_value())
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed while encoding customer_acceptance to value")?
            .map(Secret::new)
            .or(payment_attempt.customer_acceptance);

        let customer_acceptance = request.customer_acceptance.clone().or(payment_attempt
            .customer_acceptance
            .clone()
            .map(|customer_acceptance| {
                customer_acceptance
                    .expose()
                    .parse_value("CustomerAcceptance")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed while deserializing customer_acceptance")
            })
            .transpose()?);

        // A recurring payment against a vault-held card authorizes on the network transaction ID
        // rather than on a connector mandate, so surface it as the mandate reference for the
        // connector to issue a merchant initiated transaction.
        let recurring_details = request.recurring_details.clone();

        let mandate_id = recurring_details
            .clone()
            .map(hyperswitch_domain_models::payment_method_data::RecurringDetails::from)
            .and_then(|details| {
                details.get_mandate_reference_id_and_external_vault_pmd_for_proxy_flow()
            })
            .map(|(mandate_reference_id, _external_vault_pmd)| {
                hyperswitch_domain_models::mandates::MandateIds {
                    mandate_id: None,
                    mandate_reference_id: Some(mandate_reference_id),
                }
            });

        let payment_data = PaymentData {
            capture_feature_metadata: None,
            flow: PhantomData,
            previous_db_records: (payment_attempt.clone(), payment_intent.clone()),
            payment_intent,
            currency,
            amount,
            mandate_id,
            mandate_connector: None,
            setup_mandate: None,
            customer_acceptance,
            token: request.payment_token.clone(),
            address: PaymentAddress::new(
                shipping_address.as_ref().map(From::from),
                billing_address.as_ref().map(From::from),
                payment_method_billing.as_ref().map(From::from),
                business_profile.use_billing_as_payment_method_billing,
            ),
            token_data: None,
            confirm: Some(true),
            payment_attempt,
            payment_method_data: None,
            payment_method_token: None,
            payment_method_info,
            force_sync: None,
            all_keys_required: None,
            refunds: vec![],
            disputes: vec![],
            attempts: None,
            sessions_token: vec![],
            card_cvc: None,
            creds_identifier: None,
            pm_token: None,
            connector_customer_id: None,
            recurring_mandate_payment_data: None,
            multiple_capture_data: None,
            redirect_response: None,
            surcharge_details: None,
            frm_message: None,
            payment_link_data: None,
            incremental_authorization_details: None,
            authorizations: vec![],
            authentication: None,
            recurring_details,
            poll_config: None,
            tax_data: None,
            session_id: None,
            service_details: None,
            card_testing_guard_data: None,
            vault_operation: None,
            threeds_method_comp_ind: None,
            whole_connector_response: None,
            is_manual_retry_enabled: business_profile.is_manual_retry_enabled,
            is_l2_l3_enabled: business_profile.is_l2_l3_enabled,
            external_authentication_data: request.three_ds_data.clone(),
            vault_session_details: None,
            external_vault_pmd,
            client_session_id: None,
            update_request_fields: None,
        };

        let get_trackers_response = operations::GetTrackerResponse {
            operation: Box::new(*self),
            customer_details: Some(customer_details),
            payment_data,
            business_profile,
            mandate_type: None,
        };

        Ok(get_trackers_response)
    }
}

#[async_trait]
impl<F: Clone + Sync> UpdateTracker<F, PaymentData<F>, PaymentsRequest>
    for PaymentExternalVaultProxyConfirm
{
    #[instrument(skip_all)]
    async fn update_trackers<'b>(
        &'b self,
        state: &'b SessionState,
        _req_state: ReqState,
        processor: &domain::Processor,
        mut payment_data: PaymentData<F>,
        _frm_suggestion: Option<FrmSuggestion>,
        _header_payload: hyperswitch_domain_models::payments::HeaderPayload,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
    ) -> RouterResult<(
        BoxedOperation<'b, F, PaymentsRequest, PaymentData<F>>,
        PaymentData<F>,
    )>
    where
        F: 'b + Send,
    {
        let storage_scheme = processor.get_storage_scheme();
        let key_store = processor.get_key_store();

        let connector = payment_data.payment_attempt.connector.clone();
        let account_information = payment_data.payment_attempt.account_information.clone();
        let merchant_connector_id = payment_data.payment_attempt.merchant_connector_id.clone();

        let payment_method = payment_data.payment_attempt.payment_method;
        let authentication_type = payment_data.payment_attempt.authentication_type;
        let connector_request_reference_id = payment_data
            .payment_attempt
            .connector_request_reference_id
            .clone();

        let (
            intent_status,
            attempt_status,
            error_code,
            error_message,
            external_three_ds_authentication_attempted,
            external_threeds_authentication_type,
            authentication_connector,
            authentication_id,
        ) = match payment_data.authentication.as_ref() {
            Some(authentication_store) => {
                let authentication = &authentication_store.authentication;
                let external_three_ds_authentication_attempted =
                    Some(authentication.is_separate_authn_required());
                let external_threeds_authentication_type = authentication.authentication_type;
                let authentication_connector = authentication.authentication_connector.clone();
                let authentication_id = Some(authentication.authentication_id.clone());
                if authentication.authentication_status.is_failed() {
                    (
                        storage_enums::IntentStatus::Failed,
                        storage_enums::AttemptStatus::Failure,
                        Some(Some("EXTERNAL_AUTHENTICATION_FAILURE".to_string())),
                        Some(Some("external authentication failure".to_string())),
                        external_three_ds_authentication_attempted,
                        external_threeds_authentication_type,
                        authentication_connector,
                        authentication_id,
                    )
                } else if authentication.is_separate_authn_required() {
                    (
                        storage_enums::IntentStatus::RequiresCustomerAction,
                        storage_enums::AttemptStatus::AuthenticationPending,
                        None,
                        None,
                        external_three_ds_authentication_attempted,
                        external_threeds_authentication_type,
                        authentication_connector,
                        authentication_id,
                    )
                } else {
                    (
                        storage_enums::IntentStatus::Processing,
                        storage_enums::AttemptStatus::Pending,
                        None,
                        None,
                        external_three_ds_authentication_attempted,
                        external_threeds_authentication_type,
                        authentication_connector,
                        authentication_id,
                    )
                }
            }
            None => (
                storage_enums::IntentStatus::Processing,
                storage_enums::AttemptStatus::Pending,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        };

        let updated_payment_attempt = state
            .store
            .update_payment_attempt_with_attempt_id(
                payment_data.payment_attempt.clone(),
                storage::PaymentAttemptUpdate::ConfirmUpdate {
                    setup_future_usage_applied: payment_data
                        .payment_attempt
                        .setup_future_usage_applied,
                    currency: payment_data.currency,
                    status: attempt_status,
                    payment_method,
                    authentication_type,
                    capture_method: payment_data.payment_attempt.capture_method,
                    browser_info: payment_data.payment_attempt.browser_info.clone(),
                    connector,
                    account_information,
                    payment_token: payment_data.token.clone(),
                    payment_method_data: payment_data.payment_attempt.payment_method_data.clone(),
                    payment_method_type: payment_data.payment_attempt.payment_method_type,
                    payment_experience: payment_data.payment_attempt.payment_experience,
                    business_sub_label: payment_data.payment_attempt.business_sub_label.clone(),
                    straight_through_algorithm: payment_data
                        .payment_attempt
                        .straight_through_algorithm
                        .clone(),
                    error_code,
                    error_message,
                    updated_by: storage_scheme.inner().to_string(),
                    merchant_connector_id,
                    external_three_ds_authentication_attempted,
                    external_threeds_authentication_type,
                    authentication_connector,
                    authentication_id,
                    payment_method_billing_address_id: payment_data
                        .payment_attempt
                        .payment_method_billing_address_id
                        .clone(),
                    fingerprint_id: payment_data.payment_attempt.fingerprint_id.clone(),
                    fingerprint_type: payment_data.payment_attempt.fingerprint_type,
                    payment_method_id: payment_data.payment_attempt.payment_method_id.clone(),
                    client_source: None,
                    client_version: None,
                    customer_acceptance: payment_data.payment_attempt.customer_acceptance.clone(),
                    net_amount:
                        hyperswitch_domain_models::payments::payment_attempt::NetAmount::new(
                            payment_data.payment_attempt.net_amount.get_order_amount(),
                            payment_data.payment_intent.shipping_cost,
                            payment_data
                                .payment_attempt
                                .net_amount
                                .get_order_tax_amount(),
                            None,
                            None,
                            payment_data
                                .payment_attempt
                                .net_amount
                                .get_installment_interest(),
                            payment_data.payment_attempt.net_amount.get_offer_amount(),
                        ),
                    connector_mandate_detail: payment_data
                        .payment_attempt
                        .connector_mandate_detail
                        .clone(),
                    card_discovery: None,
                    routing_approach: payment_data.payment_attempt.routing_approach.clone(),
                    connector_request_reference_id,
                    network_transaction_id: payment_data
                        .payment_attempt
                        .network_transaction_id
                        .clone(),
                    is_stored_credential: payment_data.payment_attempt.is_stored_credential,
                    request_extended_authorization: payment_data
                        .payment_attempt
                        .request_extended_authorization,
                    tokenization: payment_data.payment_attempt.get_tokenization_strategy(),
                    installment_data: None,
                    network_transaction_link_id: None,
                    external_surcharge_details: payment_data
                        .payment_attempt
                        .external_surcharge_details
                        .clone(),
                    applied_offer_details: payment_data
                        .payment_attempt
                        .applied_offer_details
                        .clone(),
                    applied_overrides: payment_data.payment_attempt.applied_overrides.clone(),
                    active_frm_id: payment_data
                        .frm_message
                        .as_ref()
                        .map(|fraud_check| fraud_check.frm_id.clone()),
                },
                storage_scheme,
                key_store,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;

        payment_data.payment_attempt = updated_payment_attempt;

        if payment_data.payment_intent.status != intent_status {
            let updated_payment_intent = state
                .store
                .update_payment_intent(
                    payment_data.payment_intent.clone(),
                    storage::PaymentIntentUpdate::PGStatusUpdate {
                        status: intent_status,
                        updated_by: storage_scheme.inner().to_string(),
                        incremental_authorization_allowed: payment_data
                            .payment_intent
                            .incremental_authorization_allowed,
                        feature_metadata: payment_data.payment_intent.feature_metadata.clone(),
                    },
                    key_store,
                    storage_scheme,
                )
                .await
                .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;
            payment_data.payment_intent = updated_payment_intent;
        }

        Ok((Box::new(*self), payment_data))
    }
}

impl<F: Send + Clone + Sync> ValidateRequest<F, PaymentsRequest, PaymentData<F>>
    for PaymentExternalVaultProxyConfirm
{
    #[instrument(skip_all)]
    fn validate_request<'a, 'b>(
        &'b self,
        request: &PaymentsRequest,
        processor: &'a domain::Processor,
    ) -> RouterResult<(
        ExternalVaultProxyOperation<'b, F>,
        operations::ValidateResult,
    )> {
        validate_proxy_wallet_request(request)?;
        let payment_id = request
            .payment_id
            .clone()
            .ok_or(errors::ApiErrorResponse::PaymentNotFound)?;

        Ok((
            Box::new(*self),
            operations::ValidateResult {
                merchant_id: processor.get_account().get_id().to_owned(),
                payment_id,
                storage_scheme: processor.get_account().storage_scheme,
                requeue: false,
            },
        ))
    }
}

#[async_trait]
impl<F: Clone + Send + Sync> Domain<F, PaymentsRequest, PaymentData<F>>
    for PaymentExternalVaultProxyConfirm
{
    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn fetch_payment_method(
        &self,
        state: &SessionState,
        req: &PaymentsRequest,
        platform: &domain::Platform,
        feature_config: &core_utils::FeatureConfig,
        profile_id_from_auth_layer: Option<&common_utils::id_type::ProfileId>,
        payment_pre_fetched_info: Option<&operations::PaymentPreFetchedInformation>,
    ) -> RouterResult<PaymentMethodFetchData> {
        let payment_id = req
            .payment_id
            .as_ref()
            .get_required_value("payment_id")?
            .get_payment_intent_id()
            .change_context(errors::ApiErrorResponse::PaymentNotFound)?;
        let payment_intent = match payment_pre_fetched_info {
            Some(info) => {
                helpers::validate_payment_profile(
                    profile_id_from_auth_layer,
                    info.payment_intent.profile_id.as_ref(),
                )?;
                info.payment_intent.clone()
            }
            None => helpers::find_payment_intent(
                state.store.as_ref(),
                &payment_id,
                &platform.get_processor().get_processor_merchant_id(),
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
                profile_id_from_auth_layer,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?,
        };
        // Only the saved-card token flow (`VaultCardTokenData`) needs an up-front fetch. The inline
        // `VaultDataCard` flow carries the card on the request and is parsed in `get_trackers`.
        let card_token = req
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.payment_method_data.as_ref())
            .and_then(|pmd| match pmd {
                api_models::payments::PaymentMethodData::VaultCardTokenData(token_data) => {
                    Some(domain::CardToken {
                        card_cvc: token_data.card_cvc.clone(),
                        card_holder_name: token_data.card_holder_name.clone(),
                        card_cvc_token: None,
                    })
                }
                _ => None,
            });

        // A fetch is only needed for the saved-card token flow, and only when the org is eligible
        // for the modular PM service. Every other case has nothing to fetch up front.
        let mut fetch_data = match card_token {
            Some(card_token) if feature_config.is_payment_method_modular_allowed => {
                // 1. Resolve the payment_token to the actual stored payment_method_id via Redis.
                //    This uses the same key construction as the regular Confirm flow's
                //    fetch_payment_method (`pm_token_{token}_{payment_method}_hyperswitch`).
                let payment_token = req
                    .payment_token
                    .clone()
                    .get_required_value("payment_token")
                    .attach_printable("payment_token is required for the vault card token flow")?;

                let token_data =
                    helpers::retrieve_payment_token_data(state, payment_token, req.payment_method)
                        .await?;

                let payment_method_id = match token_data {
                    storage::PaymentTokenData::Permanent(card_token_data)
                    | storage::PaymentTokenData::PermanentCard(card_token_data) => {
                        card_token_data.payment_method_id
                    }
                    _ => None,
                }
                .get_required_value("payment_method_id")
                .attach_printable("could not resolve a payment_method_id from the payment_token")?;

                // 2. Retrieve the external vault tokens for that payment method from the modular PM
                //    service.
                let profile_id = payment_intent
                    .profile_id
                    .as_ref()
                    .get_required_value("profile_id")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "profile_id is required to fetch external vault tokens from the modular service",
                    )?;

                let payment_method_with_raw_data =
                    pm_transformers::fetch_payment_method_from_modular_service(
                        state,
                        platform,
                        profile_id,
                        &payment_method_id,
                        Some(card_token),
                        // External vault proxy cards are not in the internal vault; requesting raw
                        // detail fails. The external vault token reference is returned without it.
                        false,
                        // Account Updater does not cover external vault cards.
                        false,
                    )
                    .await
                    .attach_printable(
                        "Failed to fetch external vault token data from the modular PM service",
                    )?;

                PaymentMethodFetchData::from_modular(payment_method_with_raw_data)
            }
            Some(_) => {
                router_env::logger::info!(
                    "Organization is not eligible for PM Modular Service; skipping external vault token fetch."
                );
                PaymentMethodFetchData::default()
            }
            // Not a token flow — nothing to fetch up front.
            None => PaymentMethodFetchData::default(),
        };
        fetch_data.payment_intent = Some(payment_intent);

        Ok(fetch_data)
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn create_payment_method(
        &self,
        state: &SessionState,
        _req: &PaymentsRequest,
        platform: &domain::Platform,
        payment_data: &mut PaymentData<F>,
        customer: Option<&domain::Customer>,
        business_profile: &domain::Profile,
        _feature_config: &core_utils::FeatureConfig,
    ) -> RouterResult<()> {
        // Only create if customer has given acceptance
        if payment_data.customer_acceptance.is_none() {
            router_env::logger::info!("Skipping PM creation: customer_acceptance is None");
            return Ok(());
        }

        let existing_pm_id = payment_data
            .payment_method_info
            .as_ref()
            .map(|existing_pm| existing_pm.get_id().clone())
            .or_else(|| payment_data.payment_attempt.payment_method_id.clone());
        if let Some(existing_pm_id) = existing_pm_id {
            if payment_data.payment_method_info.is_none() {
                match pm_transformers::fetch_payment_method_from_modular_service(
                    state,
                    platform,
                    business_profile.get_id(),
                    &existing_pm_id,
                    None,
                    false,
                    false,
                )
                .await
                {
                    Ok(payment_method_with_raw_data) => {
                        let mut pm_info = payment_method_with_raw_data.payment_method;
                        pm_info.version = common_enums::ApiVersion::V2;
                        payment_data.set_payment_method_info(Some(pm_info));
                    }
                    Err(err) => {
                        router_env::logger::error!(error=?err, "Failed to re-fetch existing PM on 3DS resume for acknowledgement path");
                    }
                }
            }
            router_env::logger::info!(
                "Reusing existing payment method; skipping duplicate PM creation"
            );
            payment_data.set_payment_method_id_in_attempt(Some(existing_pm_id));
            return Ok(());
        }
        // Only create for ExternalVaultCard (proxy card flow)
        let mut vault_card = match payment_data.external_vault_pmd.clone() {
            Some(
                hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData::Card(
                    card,
                ),
            ) => *card,
            Some(other) => {
                router_env::logger::info!(?other, "Skipping PM creation: external_vault_pmd is not a Card variant");
                return Ok(());
            }
            None => {
                router_env::logger::info!("Skipping PM creation: external_vault_pmd is None");
                return Ok(());
            }
        };
        let global_customer_id = customer
            .ok_or(errors::ApiErrorResponse::CustomerNotFound)?
            .get_global_id()
            .cloned()
            .get_required_value("id")?;
        let payment_method = payment_data
            .payment_attempt
            .payment_method
            .unwrap_or(common_enums::PaymentMethod::Card);
        let payment_method_type = payment_data.payment_attempt.payment_method_type;

        // When the external vault is the hyperswitch vault, the `card_number` carried on the request
        // is a *temporary* vault token. Exchange it for the permanent payment method id (served by
        // the external SaaS PM service) and persist that as the token in the PM entry. The external
        // service is a separate deployment, so authenticate with the external vault connector
        // account's credentials (api-key + profile id) fetched from the profile's vault MCA. For any
        // other vault, the request token is stored as-is.
        if business_profile
            .external_vault_details
            .is_hyperswitch_vault()
        {
            let vault_connector_id = business_profile
                .external_vault_details
                .get_vault_connector_id()
                .get_required_value("external vault connector id")?;

            let vault_mca = state
                .accounts_store
                .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                    platform.get_processor().get_account().get_id(),
                    &vault_connector_id,
                    platform.get_processor().get_key_store(),
                )
                .await
                .to_not_found_response(
                    errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                        id: vault_connector_id.get_string_repr().to_string(),
                    },
                )?;

            let (api_key, vault_profile_id) = match vault_mca
                .get_connector_account_details()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to parse external vault connector auth")?
            {
                hyperswitch_domain_models::router_data::ConnectorAuthType::SignatureKey {
                    api_key,
                    api_secret,
                    ..
                } => Ok((api_key, api_secret)),
                _ => Err(error_stack::report!(
                    errors::ApiErrorResponse::InternalServerError
                )
                .attach_printable(
                    "Unexpected auth type for hyperswitch external vault connector; expected SignatureKey",
                )),
            }?;

            let temporary_token = vault_card.card_number.clone().expose();
            let permanent_pm_id = pm_transformers::get_permanent_pm_id_from_temporary_token(
                state,
                api_key,
                vault_profile_id,
                temporary_token,
            )
            .await?;
            vault_card.card_number = Secret::new(permanent_pm_id);
        }

        match pm_transformers::create_proxy_card_payment_method_in_modular_service(
            state,
            platform.get_provider().get_account().get_id(),
            platform.get_processor().get_account().get_id(),
            business_profile.get_id(),
            payment_method,
            payment_method_type,
            vault_card,
            payment_data.address.get_payment_method_billing().cloned(),
            global_customer_id,
        )
        .await
        {
            Ok(mut pm_info) => {
                router_env::logger::info!(
                    "Proxy card payment method created in modular service successfully"
                );
                // The payment method is created in the modular (V2) payment method service.
                // Mark it as such so the post-payment acknowledgement path
                // (`handle_pm_and_mandate_post_update` -> `should_use_modular_pm_path`) is taken
                // and the modular PM status is acknowledged (new -> active). Without this the PM
                // defaults to `version: V1`, the gate falls back to the legacy `save_pm_and_mandate`
                // path, and the acknowledgement call is never made.
                pm_info.version = common_enums::ApiVersion::V2;
                payment_data.set_payment_method_id_in_attempt(Some(pm_info.get_id().clone()));
                payment_data.set_payment_method_info(Some(pm_info));
            }
            Err(err) => {
                router_env::logger::error!(error=?err, "Failed to create proxy card PM in modular service for external vault proxy");
            }
        }
        Ok(())
    }

    #[cfg(feature = "v1")]
    async fn call_external_three_ds_authentication_if_eligible<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        should_continue_confirm_transaction: &mut bool,
        connector_call_type: &ConnectorCallType,
        business_profile: &domain::Profile,
        processor: &domain::Processor,
        initiator: Option<&domain::Initiator>,
        mandate_type: Option<MandateTransactionType>,
    ) -> CustomResult<(), errors::ApiErrorResponse> {
        let external_authentication_flow =
            helpers::get_payment_external_authentication_flow_during_confirm_proxy(
                payment_data,
                connector_call_type,
                mandate_type,
            );
        router_env::logger::info!(
            debug_external_authentication_flow = ?external_authentication_flow,
            debug_authentication_id = ?payment_data.payment_attempt.authentication_id,
            debug_external_three_ds_authentication_attempted = ?payment_data.payment_attempt.external_three_ds_authentication_attempted,
            "DEBUG_PROXY_AUTH_FLOW_DECISION"
        );
        payment_data.authentication = match external_authentication_flow {
            Some(helpers::PaymentExternalAuthenticationFlowProxy::PreAuthenticationFlow) => {
                let (authentication_store, alias_token) =
                    Box::pin(authentication_core::perform_pre_authentication_proxy(
                        state,
                        processor,
                        initiator,
                        business_profile,
                        payment_data,
                    ))
                    .await?;
                if let Some(authentication_store) = authentication_store.as_ref() {
                    if authentication_store
                        .authentication
                        .is_separate_authn_required()
                        || authentication_store
                            .authentication
                            .authentication_status
                            .is_failed()
                    {
                        *should_continue_confirm_transaction = false;
                        let authentication_connector = authentication_store
                            .authentication
                            .authentication_connector
                            .clone()
                            .ok_or(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable(
                                "authentication_connector not present in authentication record",
                            )?;
                        let connector = authentication_connector
                            .parse::<common_enums::connector_enums::Connector>()
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Invalid authentication connector name")?;
                        let dimensions = dimension_state::Dimensions::new()
                            .with_processor_merchant_id(processor.get_processor_merchant_id())
                            .with_connector(connector);
                        let poll_config = dimensions
                            .get_poll_config_external_three_ds(
                                state.store.as_ref(),
                                state.superposition_service.as_ref(),
                                Some(payment_data.payment_intent.get_id()),
                            )
                            .await;
                        payment_data.poll_config = Some(poll_config);
                    }
                }
                if let Some(token) = alias_token {
                    payment_data.token = Some(token);
                }
                authentication_store
            }
            Some(helpers::PaymentExternalAuthenticationFlowProxy::PostAuthenticationFlow {
                authentication_id,
            }) => {
                let authentication_store =
                    Box::pin(authentication_core::perform_post_authentication_proxy(
                        state,
                        processor,
                        initiator,
                        business_profile,
                        payment_data,
                        authentication_id,
                    ))
                    .await?;
                if authentication_store.authentication.authentication_status
                    != common_enums::AuthenticationStatus::Success
                {
                    *should_continue_confirm_transaction = false;
                }
                router_env::logger::info!(
                    debug_authentication_status = ?authentication_store.authentication.authentication_status,
                    debug_should_continue_confirm_transaction = *should_continue_confirm_transaction,
                    "DEBUG_PROXY_POST_AUTH_RESULT"
                );
                Some(authentication_store)
            }
            None => None,
        };
        Ok(())
    }

    #[instrument(skip_all)]
    async fn get_or_create_customer_details<'a>(
        &'a self,
        state: &SessionState,
        payment_data: &mut PaymentData<F>,
        request: Option<CustomerDetails>,
        provider: &domain::Provider,
        initiator: Option<&domain::Initiator>,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
        _mandate_type: Option<MandateTransactionType>,
    ) -> CustomResult<
        (ExternalVaultProxyOperation<'a, F>, Option<domain::Customer>),
        errors::StorageError,
    > {
        helpers::create_customer_if_not_exist(
            state,
            Box::new(*self),
            payment_data,
            request,
            provider,
            initiator,
            _dimensions,
        )
        .await
    }

    #[instrument(skip_all)]
    async fn make_pm_data<'a>(
        &'a self,
        _state: &'a SessionState,
        _payment_data: &mut PaymentData<F>,
        _storage_scheme: storage_enums::MerchantStorageScheme,
        _platform: &domain::Platform,
        _business_profile: &domain::Profile,
        _should_retry_with_pan: bool,
    ) -> RouterResult<(
        ExternalVaultProxyOperation<'a, F>,
        Option<domain::PaymentMethodData>,
        Option<String>,
    )> {
        // The payment method data comes from external_vault_pmd, not pm_data
        // Return None here; the transformer will extract from external_vault_pmd
        Ok((Box::new(*self), None, None))
    }

    async fn get_connector<'a>(
        &'a self,
        _processor: &domain::Processor,
        state: &SessionState,
        _request: &PaymentsRequest,
        _payment_intent: &storage::PaymentIntent,
    ) -> CustomResult<api::ConnectorChoice, errors::ApiErrorResponse> {
        helpers::get_connector_default(state, None).await
    }
}
