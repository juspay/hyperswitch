use std::collections::HashSet;

use actix_web::http::header;
use api_models::payments::Amount;
#[cfg(feature = "olap")]
use common_utils::errors::CustomResult;
use common_utils::{
    id_type::{self, GenerateId},
    types::MinorUnit,
    validation::validate_domain_against_allowed_domains,
};
use diesel_models::generic_link::PayoutLink;
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::{
    payment_method_data::{self, PaymentMethodData},
    payment_methods::PaymentMethod,
};
use router_env::{instrument, logger, which as router_env_which, Env};
use url::Url;

use super::{helpers, PayoutActionType, PayoutRequest};
#[cfg(feature = "v1")]
use crate::core::{
    payment_methods::cards::get_pm_list_context, payouts::should_allow_payouts::ShouldAllowPayouts,
};
use crate::{
    core::{
        configs::dimension_state,
        errors::{self, RouterResult},
        payment_methods::transformers as pm_transformers,
        utils as core_utils,
    },
    db::StorageInterface,
    errors::StorageError,
    routes::SessionState,
    types::{api::payouts, domain, storage},
    utils,
    utils::OptionExt,
};

pub(crate) trait PayoutExecutionKindValidation {
    fn validate_persisted_execution_kind(self, req: &PayoutRequest) -> RouterResult<()>;
    fn validate_normal_execution_kind(self) -> RouterResult<()>;
}

pub(super) async fn validate_payout_request_status(
    state: &SessionState,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
    req: &PayoutRequest,
    payout_id: &id_type::PayoutId,
    status: common_enums::PayoutStatus,
) -> RouterResult<()> {
    match req {
        PayoutRequest::Fulfill(_, PayoutActionType::Review)
        | PayoutRequest::Cancel(_, PayoutActionType::Review) => {
            let review_flow_enabled = dimensions
                .get_should_allow_review_flow(
                    state.store.as_ref(),
                    state.superposition_service.as_ref(),
                    None,
                )
                .await;

            match review_flow_enabled {
                true => Ok(()),
                false => Err(report!(errors::ApiErrorResponse::PreconditionFailed {
                    message: "Payout review flow is disabled by configuration".to_string(),
                })),
            }
        }
        PayoutRequest::Fulfill(_, PayoutActionType::Standard)
        | PayoutRequest::Cancel(_, PayoutActionType::Standard)
        | PayoutRequest::Create(_)
        | PayoutRequest::Retrieve(_)
        | PayoutRequest::Webhook(_) => Ok(()),
    }?;

    match req {
        PayoutRequest::Fulfill(_, action_type) => {
            action_type.validate_fulfillment_status(payout_id, status)
        }
        PayoutRequest::Cancel(_, action_type) => {
            action_type.validate_cancellation_status(payout_id, status)
        }
        PayoutRequest::Create(_) | PayoutRequest::Retrieve(_) | PayoutRequest::Webhook(_) => Ok(()),
    }
}

impl PayoutActionType {
    pub(super) fn validate_fulfillment_status(
        self,
        payout_id: &id_type::PayoutId,
        status: common_enums::PayoutStatus,
    ) -> RouterResult<()> {
        let (allowed, action) = match self {
            Self::Standard => (
                status == common_enums::PayoutStatus::RequiresFulfillment,
                "fulfilled",
            ),
            Self::Review => (
                status == common_enums::PayoutStatus::RequiresReview,
                "accepted",
            ),
        };
        validate_payout_action_status(payout_id, status, allowed, action)
    }

    pub(super) fn validate_cancellation_status(
        self,
        payout_id: &id_type::PayoutId,
        status: common_enums::PayoutStatus,
    ) -> RouterResult<()> {
        let (allowed, action) = match self {
            // Preserve cancellation for the existing set of non-terminal payout states.
            Self::Standard => (!helpers::is_payout_terminal_state(status), "cancelled"),
            Self::Review => (
                status == common_enums::PayoutStatus::RequiresReview,
                "rejected",
            ),
        };
        validate_payout_action_status(payout_id, status, allowed, action)
    }
}

fn validate_payout_action_status(
    payout_id: &id_type::PayoutId,
    status: common_enums::PayoutStatus,
    allowed: bool,
    action: &str,
) -> RouterResult<()> {
    if !allowed {
        return Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: format!("Payout {payout_id:?} cannot be {action} for status {status}"),
        }));
    }
    Ok(())
}

impl PayoutExecutionKindValidation for common_enums::PayoutExecutionKind {
    /// Proxy trackers allow read-only retrieval, but not normal mutation or force-sync.
    fn validate_persisted_execution_kind(self, req: &PayoutRequest) -> RouterResult<()> {
        match (self, req) {
            (Self::Normal, _) => Ok(()),
            (Self::ExternalVaultProxy, PayoutRequest::Retrieve(retrieve))
                if retrieve.force_sync != Some(true) =>
            {
                Ok(())
            }
            (Self::ExternalVaultProxy, _) => {
                Err(report!(errors::ApiErrorResponse::NotImplemented {
                    message: errors::NotImplementedMessage::Reason(
                        "external vault proxy payout mutation and force-sync".to_owned(),
                    ),
                }))
            }
        }
    }

    /// Block proxy attempts at normal raw-card, locker, retry and scheduler boundaries.
    fn validate_normal_execution_kind(self) -> RouterResult<()> {
        match self {
            Self::Normal => Ok(()),
            Self::ExternalVaultProxy => {
                Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                    message: "External vault proxy payouts cannot use normal payout execution"
                        .to_owned(),
                }))
            }
        }
    }
}

#[cfg(feature = "v1")]
pub(super) fn invalid_payout_request(
    message: &str,
) -> error_stack::Report<errors::ApiErrorResponse> {
    report!(errors::ApiErrorResponse::InvalidRequestData {
        message: message.to_owned(),
    })
}

#[cfg(feature = "v1")]
pub(super) fn validate_payout_condition(invalid: bool, message: &str) -> RouterResult<()> {
    match invalid {
        true => Err(invalid_payout_request(message)),
        false => Ok(()),
    }
}

/// Update and confirm share the same immutable payout value and customer identity fields.
pub(super) fn validate_payout_mutation_request(
    req: &payouts::PayoutCreateRequest,
) -> RouterResult<()> {
    let invalid_field = [
        req.amount.is_some().then_some("amount"),
        req.currency.is_some().then_some("currency"),
        req.get_customer_id().is_some().then_some("customer_id"),
    ]
    .into_iter()
    .flatten()
    .next();

    match invalid_field {
        Some(field) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: format!("{field} cannot be updated through this payout API"),
        })),
        None => Ok(()),
    }
}

#[cfg(feature = "v1")]
pub(super) fn validate_payout_method_source(
    req: &payouts::PayoutCreateRequest,
    persisted_payout_method_id: Option<&str>,
) -> RouterResult<()> {
    validate_payout_condition(
        req.payout_method_data.is_some()
            && (req.payout_method_id.is_some() || persisted_payout_method_id.is_some()),
        "Inline payout_method_data cannot be used with a saved payout_method_id",
    )
}

#[cfg(feature = "v1")]
async fn get_and_validate_payout_customer(
    state: &SessionState,
    platform: &domain::Platform,
    req: &payouts::PayoutCreateRequest,
) -> RouterResult<Option<domain::Customer>> {
    match req.get_customer_id() {
        Some(customer_id) => helpers::get_existing_customer_details(state, customer_id, platform)
            .await
            .map(Some),
        None => Err(report!(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "customer_id".into(),
        })),
    }
}

/// Validate payout ID uniqueness within the merchant's storage scheme.
#[instrument(skip(db))]
pub async fn validate_uniqueness_of_payout_id_against_merchant_id(
    db: &dyn StorageInterface,
    payout_id: &id_type::PayoutId,
    merchant_id: &id_type::MerchantId,
    merchant_key_store: &domain::MerchantKeyStore,
    storage_scheme: storage::enums::MerchantStorageScheme,
) -> RouterResult<Option<storage::Payouts>> {
    let maybe_payouts = db
        .find_optional_payout_by_merchant_id_payout_id(
            merchant_id,
            payout_id,
            merchant_key_store,
            storage_scheme,
        )
        .await;
    match maybe_payouts {
        Err(err) => {
            let storage_err = err.current_context();
            match storage_err {
                StorageError::ValueNotFound(_) => Ok(None),
                _ => Err(err
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed while finding payout_attempt, database error")),
            }
        }
        Ok(payout) => Ok(payout),
    }
}

#[cfg(feature = "v2")]
pub async fn validate_create_request(
    _state: &SessionState,
    _platform: &domain::Platform,
    _req: &payouts::PayoutCreateRequest,
    _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<(
    String,
    Option<payouts::PayoutMethodData>,
    domain::Profile,
    Option<domain::Customer>,
    Option<PaymentMethod>,
)> {
    todo!()
}

#[cfg(feature = "v1")]
pub async fn validate_create_request(
    state: &SessionState,
    platform: &domain::Platform,
    req: &payouts::PayoutCreateRequest,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<(
    id_type::PayoutId,
    Option<payouts::PayoutMethodData>,
    domain::Profile,
    Option<domain::Customer>,
    Option<PaymentMethod>,
)> {
    validate_payout_method_source(req, None)?;

    if req.payout_method_id.is_some() && req.confirm != Some(true) {
        return Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "Confirm must be true for recurring payouts".to_string(),
        }));
    }
    let merchant_id = platform.get_processor().get_account().get_id();

    if let Some(payout_link) = &req.payout_link {
        if *payout_link {
            validate_payout_link_request(req)?;
        }
    };

    // Merchant ID
    let predicate = req.merchant_id.as_ref().map(|mid| mid != merchant_id);
    utils::when(predicate.unwrap_or(false), || {
        Err(report!(errors::ApiErrorResponse::InvalidDataFormat {
            field_name: "merchant_id".into(),
            expected_format: "merchant_id from merchant account".to_string(),
        })
        .attach_printable("invalid merchant_id in request"))
    })?;

    // Resolve the profile before checking its payout limit.
    let business_profile = core_utils::get_profile_from_business_details(
        req.business_country,
        req.business_label.as_ref(),
        platform.get_processor(),
        req.profile_id.as_ref(),
        state.accounts_store.as_ref(),
    )
    .await?;
    let profile_id = business_profile.get_id().to_owned();
    let profile_dimensions = dimensions
        .with_organization_id(
            platform
                .get_processor()
                .get_account()
                .get_org_id()
                .to_owned(),
        )
        .with_profile_id(profile_id.clone());

    validate_payout_amount_against_config(
        state,
        &profile_dimensions,
        &profile_id,
        req.amount,
        req.currency,
    )
    .await?;

    // Payout ID
    let db: &dyn StorageInterface = &*state.store;
    let payout_id = match req.payout_id.as_ref() {
        Some(provided_payout_id) => provided_payout_id.clone(),
        None => id_type::PayoutId::generate(),
    };

    match validate_uniqueness_of_payout_id_against_merchant_id(
        db,
        &payout_id,
        merchant_id,
        platform.get_processor().get_key_store(),
        platform.get_processor().get_account().storage_scheme,
    )
    .await
    .attach_printable_lazy(|| {
        format!(
            "Unique violation while checking payout_id: {payout_id:?} against merchant_id: {merchant_id:?}"
        )
    })? {
        Some(_) => Err(report!(errors::ApiErrorResponse::DuplicatePayout {
            payout_id: payout_id.clone()
        })),
        None => Ok(()),
    }?;

    let business_profile = core_utils::get_profile_from_business_details(
        req.business_country,
        req.business_label.as_ref(),
        platform.get_processor(),
        req.profile_id.as_ref(),
        state.accounts_store.as_ref(),
    )
    .await?;
    let profile_id = business_profile.get_id().to_owned();

    let customer = get_and_validate_payout_customer(state, platform, req).await?;

    let payment_method: Option<PaymentMethod> =
        match (req.payout_token.as_ref(), req.payout_method_id.clone()) {
            (Some(_), Some(_)) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: "Only one of payout_method_id or payout_token should be provided."
                    .to_string(),
            })),
            (None, Some(payment_method_id)) => match customer.as_ref() {
                Some(customer) => {
                    let payment_method = db
                        .find_payment_method(
                            platform.get_processor().get_key_store(),
                            &payment_method_id,
                            platform.get_processor().get_account().storage_scheme,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
                        .attach_printable("Unable to find payment method")?;

                    let pm_customer_id = payment_method
                        .customer_id
                        .clone()
                        .get_required_value("customer_id")?;

                    utils::when(pm_customer_id != *customer.get_id(), || {
                        Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                        message: "Payment method does not belong to this customer_id".to_string(),
                    })
                    .attach_printable(
                        "customer_id in payment_method does not match with customer_id in request",
                    ))
                    })?;
                    Ok(Some(payment_method))
                }
                None => Err(report!(errors::ApiErrorResponse::MissingRequiredField {
                    field_name: "customer_id when payment_method_id is passed".into(),
                })),
            },
            _ => Ok(None),
        }?;

    // payout_token
    let payout_method_data = match (
        req.payout_token.as_ref(),
        customer.as_ref(),
        payment_method.as_ref(),
    ) {
        (Some(_), None, _) => Err(report!(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "customer or customer_id when payout_token is provided".into()
        })),
        (Some(payout_token), Some(customer), _) => {
            Box::pin(helpers::make_payout_method_data(
                state,
                req.payout_method_data.as_ref(),
                Some(payout_token),
                customer.get_id(),
                platform.get_processor().get_account().get_id(),
                req.payout_type,
                platform.get_processor().get_key_store(),
                None,
                platform.get_processor().get_account().storage_scheme,
            ))
            .await
        }
        (_, Some(_), Some(payment_method)) => {
            // Check if we have a stored transfer_method_id first
            if payment_method
                .get_common_mandate_reference()
                .ok()
                .and_then(|common_mandate_ref| common_mandate_ref.payouts)
                .map(|payouts_mandate_ref| !payouts_mandate_ref.0.is_empty())
                .unwrap_or(false)
            {
                Ok(None)
            } else {
                // No transfer_method_id available, proceed with vault fetch for raw card details
                get_payout_method_data_generic(
                    state,
                    platform,
                    payment_method,
                    &profile_id,
                    dimensions,
                )
                .await
            }
        }
        _ => Ok(None),
    }?;

    let payment_method_type = ShouldAllowPayouts::get_resolved_payment_method_type(
        req.payout_method_data
            .as_ref()
            .or(payout_method_data.as_ref()),
        payment_method.as_ref(),
        None,
    );
    ShouldAllowPayouts::ensure_payouts_enabled(
        state,
        platform,
        Some(&profile_id),
        payment_method_type,
    )
    .await?;

    Ok((
        payout_id,
        payout_method_data,
        business_profile,
        customer,
        payment_method,
    ))
}

pub(crate) fn validate_payout_amount(
    amount: Amount,
    min_amount: MinorUnit,
    max_amount: MinorUnit,
) -> RouterResult<()> {
    utils::when(min_amount > max_amount, || {
        Err(report!(errors::ApiErrorResponse::PreconditionFailed {
            message: "payout amount configuration has a minimum greater than its maximum"
                .to_string(),
        }))
    })
    .and_then(|_| {
        let amount = MinorUnit::from(amount);

        utils::when(amount < min_amount || amount > max_amount, || {
            Err(report!(errors::ApiErrorResponse::PreconditionFailed {
                message: "Payout amount is not within configured limits".to_string(),
            }))
        })
    })
}

pub(crate) async fn validate_payout_amount_against_config(
    state: &SessionState,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndOrgIdAndProfileId,
    profile_id: &id_type::ProfileId,
    amount: Option<Amount>,
    currency: Option<common_enums::Currency>,
) -> RouterResult<()> {
    if let Some((amount, currency)) = amount.zip(currency) {
        let currency_dimensions = dimensions.with_currency(currency);
        let min_amount = currency_dimensions
            .get_payout_min_amount(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                Some(profile_id),
            )
            .await;
        let max_amount = currency_dimensions
            .get_payout_max_amount(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                Some(profile_id),
            )
            .await;

        validate_payout_amount(amount, min_amount, max_amount)
    } else {
        Ok(())
    }
}

#[cfg(feature = "v1")]
pub async fn get_payout_method_data_generic(
    state: &SessionState,
    platform: &domain::Platform,
    payment_method: &PaymentMethod,
    profile_id: &id_type::ProfileId,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<Option<payouts::PayoutMethodData>> {
    let feature_config = core_utils::get_feature_config(state, platform, dimensions).await;

    match feature_config.is_payment_method_modular_allowed {
        true => {
            match pm_transformers::fetch_payment_method_from_modular_service(
                state,
                platform,
                profile_id,
                payment_method.payment_method_id.as_str(),
                None,  // CVC is not collected during the eligibility check
                true,  // fetch raw card detail from the internal vault
                false, // an eligibility check is not a payment
            )
            .await
            .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
            .attach_printable("Failed to fetch payment method from modular service in Payout")?
            .raw_payment_method_data
            {
                Some(PaymentMethodData::CardWithOptionalCVC(card_details)) => Ok(Some(
                    payouts::PayoutMethodData::Card(api_models::payouts::CardPayout {
                        card_number: card_details.card_number,
                        card_holder_name: card_details.card_holder_name,
                        expiry_month: card_details.card_exp_month,
                        expiry_year: card_details.card_exp_year,
                        card_network: card_details.card_network.clone(),
                    }),
                )),
                Some(PaymentMethodData::Wallet(payment_method_data::WalletData::ApplePay(
                    data,
                ))) => match data.payment_data {
                    common_types::payments::ApplePayPaymentData::Decrypted(decrypted_data) => {
                        Ok(Some(payouts::PayoutMethodData::Wallet(
                            api_models::payouts::Wallet::ApplePayDecrypt(
                                api_models::payouts::ApplePayDecrypt {
                                    dpan: decrypted_data.application_primary_account_number,
                                    expiry_month: decrypted_data.application_expiration_month,
                                    expiry_year: decrypted_data.application_expiration_year,
                                    card_holder_name: None,
                                    card_network: data
                                        .payment_method
                                        .network
                                        .parse::<common_enums::CardNetwork>()
                                        .inspect_err(|error| {
                                            logger::warn!(
                                                ?error,
                                                unparsed_card_network = %data.payment_method.network,
                                                "Received an unrecognized card_network value from Apple Pay (Payout); defaulting to None"
                                            )
                                        })
                                        .ok(),
                                },
                            ),
                        )))
                    }
                    common_types::payments::ApplePayPaymentData::Encrypted(_) => Ok(None),
                },
                Some(PaymentMethodData::Wallet(payment_method_data::WalletData::GooglePay(
                    data,
                ))) => match data.tokenization_data {
                    common_types::payments::GpayTokenizationData::Decrypted(decrypted_data) => {
                        Ok(Some(payouts::PayoutMethodData::Wallet(
                            api_models::payouts::Wallet::GooglePayDecrypt(
                                api_models::payouts::GooglePayDecrypt {
                                    application_primary_account_number: decrypted_data
                                        .application_primary_account_number,
                                    expiry_month: decrypted_data.card_exp_month,
                                    expiry_year: decrypted_data.card_exp_year,
                                    card_network: data.info
                                        .card_network
                                        .parse::<common_enums::CardNetwork>()
                                        .inspect_err(|error| {
                                            logger::warn!(
                                                ?error,
                                                unparsed_card_network = %data.info.card_network,
                                                "Received an unrecognized card_network value from Google Pay (Payout); defaulting to None"
                                            )
                                        })
                                        .ok(),
                                    card_holder_name: None,
                                },
                            ),
                        )))
                    }
                    common_types::payments::GpayTokenizationData::Encrypted(_) => Ok(None),
                },
                Some(_) | None => Ok(None),
            }
        }
        false => {
            match get_pm_list_context(
                state,
                payment_method
                    .payment_method
                    .as_ref()
                    .get_required_value("payment_method_id")?,
                platform.get_processor().get_key_store(),
                payment_method,
                None,
                false,
                true,
                platform.get_provider(),
                None,
                None,
                None,
            )
            .await?
            {
                Some(pm) => match (pm.card_details, pm.wallet_details, pm.bank_transfer_details) {
                    (Some(card), _, _) => Ok(Some(payouts::PayoutMethodData::Card(
                        api_models::payouts::CardPayout {
                            card_number: card.card_number.get_required_value("card_number")?,
                            card_holder_name: card.card_holder_name,
                            expiry_month: card.expiry_month.get_required_value("expiry_month")?,
                            expiry_year: card.expiry_year.get_required_value("expiry_year")?,
                            card_network: card.card_network.clone(),
                        },
                    ))),
                    (_, Some(wallet), _) => match wallet {
                        payment_method_data::WalletDetail::ApplePayDecryptedData {
                            application_primary_account_number,
                            expiry_month,
                            expiry_year,
                            device_manufacturer_identifier: _,
                        } => Ok(Some(payouts::PayoutMethodData::Wallet(
                            api_models::payouts::Wallet::ApplePayDecrypt(
                                api_models::payouts::ApplePayDecrypt {
                                    dpan: application_primary_account_number,
                                    expiry_month,
                                    expiry_year,
                                    card_holder_name: None,
                                    card_network: None,
                                },
                            ),
                        ))),
                        payment_method_data::WalletDetail::GooglePayDecryptedData {
                            application_primary_account_number,
                            expiry_month,
                            expiry_year,
                            auth_method: _,
                        } => Ok(Some(payouts::PayoutMethodData::Wallet(
                            api_models::payouts::Wallet::GooglePayDecrypt(
                                api_models::payouts::GooglePayDecrypt {
                                    application_primary_account_number,
                                    expiry_month,
                                    expiry_year,
                                    card_holder_name: None,
                                    card_network: None,
                                },
                            ),
                        ))),
                    },
                    (_, _, Some(bank)) => Ok(Some(payouts::PayoutMethodData::BankTransfer(bank))),
                    _ => Ok(None),
                },
                None => Ok(None),
            }
        }
    }
}

#[cfg(feature = "v2")]
pub async fn get_payout_method_data_generic(
    state: &SessionState,
    platform: &domain::Platform,
    payment_method: &PaymentMethod,
    profile_id: &id_type::ProfileId,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> RouterResult<Option<payouts::PayoutMethodData>> {
    todo!()
}

pub fn validate_payout_link_request(
    req: &payouts::PayoutCreateRequest,
) -> Result<(), errors::ApiErrorResponse> {
    if req.confirm.unwrap_or(false) {
        return Err(errors::ApiErrorResponse::InvalidRequestData {
            message: "cannot confirm a payout while creating a payout link".to_string(),
        });
    }

    if req.customer_id.is_none() {
        return Err(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "customer or customer_id when payout_link is true".into(),
        });
    }

    Ok(())
}

#[cfg(feature = "olap")]
pub(super) fn validate_payout_list_request_for_joins(
    limit: common_utils::types::list::PageSize,
) -> CustomResult<(), errors::ApiErrorResponse> {
    use common_utils::consts::PAYOUTS_LIST_MAX_LIMIT_POST;

    utils::when(limit.as_u32() > PAYOUTS_LIST_MAX_LIMIT_POST, || {
        Err(errors::ApiErrorResponse::InvalidRequestData {
            message: format!("limit should be in between 1 and {PAYOUTS_LIST_MAX_LIMIT_POST}"),
        })
    })?;
    Ok(())
}

pub fn validate_payout_link_render_request_and_get_allowed_domains(
    request_headers: &header::HeaderMap,
    payout_link: &PayoutLink,
) -> RouterResult<HashSet<String>> {
    let link_id = payout_link.link_id.to_owned();
    let link_data = payout_link.link_data.to_owned();

    let is_test_mode_enabled = link_data.test_mode.unwrap_or(false);

    match (router_env_which(), is_test_mode_enabled) {
        // Throw error in case test_mode was enabled in production
        (Env::Production, true) => Err(report!(errors::ApiErrorResponse::LinkConfigurationError {
            message: "test_mode cannot be true for rendering payout_links in production"
                .to_string()
        })),
        // Skip all validations when test mode is enabled in non prod env
        (_, true) => Ok(HashSet::new()),
        // Otherwise, perform validations
        (_, false) => {
            // Fetch destination is "iframe"
            match request_headers.get("sec-fetch-dest").and_then(|v| v.to_str().ok()) {
                Some("iframe") => Ok(()),
                Some(requestor) => Err(report!(errors::ApiErrorResponse::AccessForbidden {
                    resource: "payout_link".to_string(),
                }))
                .attach_printable_lazy(|| {
                    format!(
                        "Access to payout_link [{link_id}] is forbidden when requested through {requestor}",

                    )
                }),
                None => Err(report!(errors::ApiErrorResponse::AccessForbidden {
                    resource: "payout_link".to_string(),
                }))
                .attach_printable_lazy(|| {
                    format!(
                        "Access to payout_link [{link_id}] is forbidden when sec-fetch-dest is not present in request headers",

                    )
                }),
            }?;

            // Validate origin / referer
            let domain_in_req = {
                let origin_or_referer = request_headers
                    .get("origin")
                    .or_else(|| request_headers.get("referer"))
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| {
                        report!(errors::ApiErrorResponse::AccessForbidden {
                            resource: "payout_link".to_string(),
                        })
                    })
                    .attach_printable_lazy(|| {
                        format!(
                            "Access to payout_link [{link_id}] is forbidden when origin or referer is not present in request headers",

                        )
                    })?;

                let url = Url::parse(origin_or_referer)
                    .map_err(|_| {
                        report!(errors::ApiErrorResponse::AccessForbidden {
                            resource: "payout_link".to_string(),
                        })
                    })
                    .attach_printable_lazy(|| {
                        format!("Invalid URL found in request headers {origin_or_referer}")
                    })?;

                url.host_str()
                    .and_then(|host| url.port().map(|port| format!("{host}:{port}")))
                    .or_else(|| url.host_str().map(String::from))
                    .ok_or_else(|| {
                        report!(errors::ApiErrorResponse::AccessForbidden {
                            resource: "payout_link".to_string(),
                        })
                    })
                    .attach_printable_lazy(|| {
                        format!("host or port not found in request headers {url:?}")
                    })?
            };

            if validate_domain_against_allowed_domains(
                &domain_in_req,
                link_data.allowed_domains.clone(),
            ) {
                Ok(link_data.allowed_domains)
            } else {
                Err(report!(errors::ApiErrorResponse::AccessForbidden {
                    resource: "payout_link".to_string(),
                }))
                .attach_printable_lazy(|| {
                    format!(
                        "Access to payout_link [{link_id}] is forbidden from requestor - {domain_in_req}",

                    )
                })
            }
        }
    }
}
