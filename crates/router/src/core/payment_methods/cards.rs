use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
};

use ::payment_methods::{
    configs::payment_connector_required_fields::{
        get_billing_required_fields, get_shipping_required_fields,
    },
    controller::PaymentMethodsController,
};
#[cfg(feature = "v1")]
use api_models::admin::PaymentMethodsEnabled;
#[cfg(feature = "v1")]
use api_models::payment_methods::{
    PaymentMethodDataWalletInfo, PaymentMethodListIntentDataInput,
    PaymentMethodSubtypeSpecificDataForClient, PaypalWalletInfo,
    ResponsePaymentMethodsEnabledForClient, WalletPaymentMethodDataForClient,
    WalletProviderDetails,
};
use api_models::{
    enums as api_enums,
    payment_methods::{
        BankAccountTokenData, Card, CardDetailUpdate, CardDetailsPaymentMethod, CardNetworkTypes,
        CountryCodeWithName, ListCountriesCurrenciesRequest, ListCountriesCurrenciesResponse,
        LockerCardResponse, MaskedBankDetails, PaymentExperienceTypes, PaymentMethodsData,
        RequestPaymentMethodTypes, RequiredFieldInfo, ResponsePaymentMethodIntermediate,
        ResponsePaymentMethodTypes, ResponsePaymentMethodsEnabled,
    },
    payments::BankCodeResponse,
    pm_auth::PaymentMethodAuthConfig,
    surcharge_decision_configs as api_surcharge_decision_configs,
};
use common_enums::{enums::MerchantStorageScheme, ConnectorType};
use common_utils::{
    consts,
    crypto::{self, Encryptable},
    encryption::Encryption,
    ext_traits::{AsyncExt, BytesExt, Encode, StringExt, ValueExt},
    generate_id, id_type,
    request::Request,
    type_name,
    types::{
        keymanager::{Identifier, KeyManagerState},
        MinorUnit,
    },
};
use diesel_models::payment_method;
use error_stack::{report, ResultExt};
use euclid::{
    dssa::graph::{AnalysisContext, CgraphExt},
    frontend::dir,
};
use hyperswitch_constraint_graph as cgraph;
use hyperswitch_domain_models::{customer::CustomerUpdate, mandates::CommonMandateReference};
#[cfg(feature = "v1")]
use hyperswitch_interfaces::api::ConnectorSpecifications;
use hyperswitch_interfaces::secrets_interface::secret_state::RawSecret;
use hyperswitch_masking::Secret;
#[cfg(feature = "v1")]
use kgraph_utils::transformers::IntoDirValue;
use router_env::instrument;
use scheduler::errors as sch_errors;
use strum::IntoEnumIterator;
use untrusted_input::IntoUntrustedInner;

#[cfg(feature = "v1")]
use super::surcharge_decision_configs::{
    perform_surcharge_decision_management_for_payment_method_list,
    perform_surcharge_decision_management_for_saved_cards,
};
#[cfg(feature = "v1")]
use super::tokenize::NetworkTokenizationProcess;
#[cfg(feature = "v1")]
use crate::core::offer_engine;
#[cfg(feature = "v1")]
use crate::core::payment_methods::{
    add_payment_method_status_update_task, get_payment_method_create_request, tokenize,
    utils::{get_merchant_pm_filter_graph, make_pm_graph, refresh_pm_filters_cache},
};
#[cfg(feature = "v1")]
use crate::core::payments::helpers as payments_helpers;
#[cfg(feature = "v1")]
use crate::core::payments::tokenization;
#[cfg(feature = "payouts")]
use crate::types::domain::types::AsyncLift;
use crate::{
    configs::settings,
    consts as router_consts,
    core::{
        configs::dimension_state,
        errors::{self, StorageErrorExt},
        payment_methods::{
            network_tokenization, transformers as payment_methods, utils as payment_method_utils,
            vault,
        },
        payments::{
            helpers,
            routing::{
                self,
                utils::{load_skip_pre_routing_config, perform_pre_routing},
                SessionFlowRoutingInput,
            },
        },
        utils as core_utils,
    },
    db, logger,
    pii::{ExposeInterface, ExposeOptionInterface, PeekInterface},
    routes::{self, metrics, payment_methods::ParentPaymentMethodToken},
    services,
    types::{
        api::{self, routing as routing_types, PaymentMethodCreateExt},
        domain::{self, Profile},
        payment_methods as pm_types,
        storage::{self, enums, PaymentMethodListContext, PaymentTokenData},
        transformers::{ForeignFrom, ForeignTryFrom},
    },
    utils,
    utils::OptionExt,
};
#[cfg(feature = "v2")]
use crate::{core::payment_methods as pm_core, headers, utils::ConnectorResponseExt};

pub struct PmCards<'a> {
    pub state: &'a routes::SessionState,
    pub provider: &'a domain::Provider,
}

#[async_trait::async_trait]
impl PaymentMethodsController for PmCards<'_> {
    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    #[allow(clippy::too_many_arguments)]
    async fn create_payment_method(
        &self,
        req: &api::PaymentMethodCreate,
        customer_id: &id_type::CustomerId,
        payment_method_id: &str,
        locker_id: Option<String>,
        merchant_id: &id_type::MerchantId,
        pm_metadata: Option<serde_json::Value>,
        customer_acceptance: Option<serde_json::Value>,
        payment_method_data: crypto::OptionalEncryptableValue,
        connector_mandate_details: Option<serde_json::Value>,
        status: Option<enums::PaymentMethodStatus>,
        network_transaction_id: Option<String>,
        payment_method_billing_address: crypto::OptionalEncryptableValue,
        network_transaction_link_id: Option<String>,
        card_scheme: Option<String>,
        network_token_requestor_reference_id: Option<String>,
        network_token_locker_id: Option<String>,
        network_token_payment_method_data: crypto::OptionalEncryptableValue,
        vault_source_details: Option<domain::PaymentMethodVaultSourceDetails>,
        payment_method_customer_details_encrypted: crypto::OptionalEncryptableValue,
        locker_fingerprint_id: Option<String>,
        initiator: Option<&domain::Initiator>,
    ) -> errors::CustomResult<domain::PaymentMethod, errors::ApiErrorResponse> {
        let db = &*self.state.store;
        let use_merchant_reference_id =
            payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
                self.state,
                self.provider,
                Some(customer_id),
            )
            .await;
        let customer = db
            .find_customer_by_customer_id_merchant_id(
                customer_id,
                merchant_id,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
                use_merchant_reference_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)?;

        let client_secret = generate_id(
            consts::ID_LENGTH,
            format!("{payment_method_id}_secret").as_str(),
        );

        let current_time = common_utils::date_time::now();

        let compat_action = super::payment_method_modular_forward_compat_action(
            self.state,
            merchant_id,
            &self.provider.get_account().organization_id,
            Some(customer_id),
        )
        .await;

        let response = db
            .insert_payment_method(
                self.provider.get_key_store(),
                domain::PaymentMethod {
                    customer_id: Some(customer.get_id().to_owned()),
                    merchant_id: merchant_id.to_owned(),
                    payment_method_id: payment_method_id.to_string(),
                    locker_id,
                    payment_method: req.payment_method,
                    payment_method_type: req.payment_method_type,
                    payment_method_issuer: req.payment_method_issuer.clone(),
                    scheme: req.card_network.clone().or(card_scheme),
                    metadata: pm_metadata.map(Secret::new),
                    payment_method_data,
                    connector_mandate_details,
                    customer_acceptance: customer_acceptance.map(Secret::new),
                    client_secret: Some(client_secret),
                    status: status.unwrap_or(enums::PaymentMethodStatus::Active),
                    network_transaction_id: network_transaction_id.to_owned(),
                    network_transaction_link_id: network_transaction_link_id.to_owned(),
                    payment_method_issuer_code: None,
                    accepted_currency: None,
                    token: None,
                    cardholder_name: None,
                    issuer_name: None,
                    issuer_country: None,
                    payer_country: None,
                    is_stored: None,
                    swift_code: None,
                    direct_debit_token: None,
                    created_at: current_time,
                    last_modified: current_time,
                    last_used_at: current_time,
                    payment_method_billing_address,
                    updated_by: None,
                    version: common_types::consts::API_VERSION,
                    network_token_requestor_reference_id,
                    network_token_locker_id,
                    network_token_payment_method_data,
                    vault_source_details: vault_source_details
                        .unwrap_or(domain::PaymentMethodVaultSourceDetails::InternalVault),
                    created_by: initiator.and_then(|initiator| initiator.to_created_by()),
                    last_modified_by: initiator.and_then(|initiator| initiator.to_created_by()),
                    customer_details: payment_method_customer_details_encrypted,
                    locker_fingerprint_id,
                    network_tokenization_data: None, // setting this to None as write path will be introduced in a later PR
                    storage_type: None,
                    compatibility_updated_at: None,
                    connector_payment_method_details: None,
                },
                self.provider.get_account().storage_scheme,
                compat_action,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to add payment method in db")?;

        if customer.default_payment_method_id.is_none() && req.payment_method.is_some() {
            let _ = self
                .set_default_payment_method(
                    merchant_id,
                    customer_id,
                    payment_method_id.to_owned(),
                    initiator,
                )
                .await
                .map_err(|error| {
                    logger::error!(?error, "Failed to set the payment method as default")
                });
        }
        Ok(response)
    }
    #[cfg(feature = "v1")]
    fn store_default_payment_method(
        &self,
        req: &api::PaymentMethodCreate,
        customer_id: &id_type::CustomerId,
        merchant_id: &id_type::MerchantId,
    ) -> (
        domain::PaymentMethodResponse,
        Option<payment_methods::DataDuplicationCheck>,
    ) {
        let pm_id = generate_id(consts::ID_LENGTH, "pm");
        let payment_method_response = domain::PaymentMethodResponse {
            merchant_id: merchant_id.to_owned(),
            customer_id: Some(customer_id.to_owned()),
            payment_method_id: pm_id,
            payment_method: req.payment_method,
            payment_method_type: req.payment_method_type,
            #[cfg(feature = "payouts")]
            bank_transfer: None,
            card: None,
            metadata: req.metadata.clone().into_untrusted_inner(),
            created: Some(common_utils::date_time::now()),
            recurring_enabled: Some(false),           //[#219]
            installment_payment_enabled: Some(false), //[#219]
            payment_experience: Some(vec![api_models::enums::PaymentExperience::RedirectToUrl]),
            last_used_at: Some(common_utils::date_time::now()),
            client_secret: None,
            locker_fingerprint_id: None,
        };

        (payment_method_response, None)
    }

    #[cfg(feature = "v2")]
    fn store_default_payment_method(
        &self,
        _req: &api::PaymentMethodCreate,
        _customer_id: &id_type::CustomerId,
        _merchant_id: &id_type::MerchantId,
    ) -> (
        api::PaymentMethodResponse,
        Option<payment_methods::DataDuplicationCheck>,
    ) {
        todo!()
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn get_or_insert_payment_method(
        &self,
        req: api::PaymentMethodCreate,
        resp: &mut domain::PaymentMethodResponse,
        customer_id: &id_type::CustomerId,
        key_store: &domain::MerchantKeyStore,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResult<domain::PaymentMethod> {
        let mut payment_method_id = resp.payment_method_id.clone();
        let mut locker_id = None;
        let db = &*self.state.store;
        let payment_method = {
            let existing_pm_by_pmid = db
                .find_payment_method(
                    key_store,
                    &payment_method_id,
                    self.provider.get_account().storage_scheme,
                )
                .await;

            if let Err(err) = existing_pm_by_pmid {
                if err.current_context().is_db_not_found() {
                    locker_id = Some(payment_method_id.clone());
                    let existing_pm_by_locker_id = db
                        .find_payment_method_by_locker_id(
                            key_store,
                            &payment_method_id,
                            self.provider.get_account().storage_scheme,
                        )
                        .await;

                    match &existing_pm_by_locker_id {
                        Ok(pm) => payment_method_id.clone_from(pm.get_id()),
                        Err(_) => payment_method_id = generate_id(consts::ID_LENGTH, "pm"),
                    };
                    existing_pm_by_locker_id
                } else {
                    Err(err)
                }
            } else {
                existing_pm_by_pmid
            }
        };
        payment_method_id.clone_into(&mut resp.payment_method_id);

        match payment_method {
            Ok(pm) => Ok(pm),
            Err(err) => {
                if err.current_context().is_db_not_found() {
                    self.insert_payment_method(
                        resp,
                        &req,
                        key_store,
                        self.provider.get_account().get_id(),
                        customer_id,
                        resp.metadata.clone().map(|val| val.expose()),
                        None,
                        locker_id,
                        None,
                        req.network_transaction_id.clone(),
                        None,
                        None,
                        None,
                        None,
                        Default::default(),
                        resp.locker_fingerprint_id.clone(),
                        initiator,
                    )
                    .await
                } else {
                    Err(err)
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Error while finding payment method")
                }
            }
        }
    }

    #[cfg(feature = "v2")]
    async fn get_or_insert_payment_method(
        &self,
        _req: api::PaymentMethodCreate,
        _resp: &mut api::PaymentMethodResponse,
        _customer_id: &id_type::CustomerId,
        _key_store: &domain::MerchantKeyStore,
    ) -> errors::RouterResult<domain::PaymentMethod> {
        todo!()
    }

    #[cfg(feature = "v1")]
    #[allow(clippy::too_many_arguments)]
    async fn save_network_token_and_update_payment_method(
        &self,
        req: &api::PaymentMethodMigrate,
        key_store: &domain::MerchantKeyStore,
        network_token_data: &api_models::payment_methods::MigrateNetworkTokenData,
        network_token_requestor_ref_id: String,
        pm_id: String,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResult<bool> {
        let payment_method_create_request =
            api::PaymentMethodCreate::get_payment_method_create_from_payment_method_migrate(
                network_token_data.network_token_number.clone(),
                req,
            );
        let customer_id = req.customer_id.clone().get_required_value("customer_id")?;

        let network_token_details = api::CardDetail {
            card_number: network_token_data.network_token_number.clone(),
            card_exp_month: network_token_data.network_token_exp_month.clone(),
            card_exp_year: network_token_data.network_token_exp_year.clone(),
            card_holder_name: network_token_data.card_holder_name.clone(),
            nick_name: network_token_data.nick_name.clone(),
            card_issuing_country: network_token_data.card_issuing_country.clone(),
            card_issuing_country_code: network_token_data.card_issuing_country_code.clone(),
            card_network: network_token_data.card_network.clone(),
            card_issuer: network_token_data.card_issuer.clone(),
            card_type: network_token_data.card_type.clone(),
            card_subtype: network_token_data.card_subtype.clone(),
            card_segment_type: network_token_data.card_segment_type,
            funding_source: network_token_data.funding_source,
            card_cvc: None,
        };

        logger::debug!(
            "Adding network token to locker for customer_id: {:?}",
            customer_id
        );

        let token_resp = Box::pin(self.add_card_to_locker(
            payment_method_create_request.clone(),
            &network_token_details,
            &customer_id,
            None,
        ))
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Add Network Token failed");
        let key_manager_state = &self.state.into();

        match token_resp {
            Ok(resp) => {
                logger::debug!("Network token added to locker");
                let (token_pm_resp, _duplication_check) = resp;
                let pm_token_details = token_pm_resp.card.as_ref().map(|card| {
                    PaymentMethodsData::Card(CardDetailsPaymentMethod::from((card.clone(), None)))
                });
                let pm_network_token_data_encrypted = pm_token_details
                    .async_map(|pm_card| {
                        core_utils::create_encrypted_data(
                            key_manager_state,
                            key_store,
                            pm_card,
                            common_utils::type_name!(payment_method::PaymentMethod),
                        )
                    })
                    .await
                    .transpose()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Unable to encrypt payment method data")?;

                let pm_update = storage::PaymentMethodUpdate::NetworkTokenDataUpdate {
                    network_token_requestor_reference_id: Some(network_token_requestor_ref_id),
                    network_token_locker_id: Some(token_pm_resp.payment_method_id),
                    network_token_payment_method_data: pm_network_token_data_encrypted
                        .map(Into::into),
                    last_modified_by: initiator
                        .and_then(|initiator| initiator.to_created_by())
                        .map(|last_modified_by| last_modified_by.to_string()),
                    network_tokenization_data: None, // setting this to None as write path will be introduced in a later PR
                };
                let db = &*self.state.store;
                let existing_pm = db
                    .find_payment_method(
                        key_store,
                        &pm_id,
                        self.provider.get_account().storage_scheme,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(format!(
                        "Failed to fetch payment method for existing pm_id: {pm_id:?} in db",
                    ))?;

                let compat_action = super::payment_method_modular_forward_compat_action(
                    self.state,
                    &existing_pm.merchant_id,
                    &self.provider.get_account().organization_id,
                    existing_pm.customer_id.as_ref(),
                )
                .await;

                db.update_payment_method(
                    key_store,
                    existing_pm,
                    pm_update,
                    self.provider.get_account().storage_scheme,
                    compat_action,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(format!(
                    "Failed to update payment method for existing pm_id: {pm_id:?} in db",
                ))?;

                logger::debug!("Network token added to locker and payment method updated");
                Ok(true)
            }
            Err(err) => {
                logger::debug!("Network token added to locker failed {:?}", err);
                Ok(false)
            }
        }
    }

    #[cfg(feature = "v1")]
    #[allow(clippy::too_many_arguments)]
    async fn insert_payment_method(
        &self,
        resp: &domain::PaymentMethodResponse,
        req: &api::PaymentMethodCreate,
        key_store: &domain::MerchantKeyStore,
        merchant_id: &id_type::MerchantId,
        customer_id: &id_type::CustomerId,
        pm_metadata: Option<serde_json::Value>,
        customer_acceptance: Option<serde_json::Value>,
        locker_id: Option<String>,
        connector_mandate_details: Option<serde_json::Value>,
        network_transaction_id: Option<String>,
        payment_method_billing_address: crypto::OptionalEncryptableValue,
        network_token_requestor_reference_id: Option<String>,
        network_token_locker_id: Option<String>,
        network_token_payment_method_data: crypto::OptionalEncryptableValue,
        vault_source_details: Option<domain::PaymentMethodVaultSourceDetails>,
        locker_fingerprint_id: Option<String>,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResult<domain::PaymentMethod> {
        let pm_card_details = match &resp.card {
            Some(card) => Some(PaymentMethodsData::Card(CardDetailsPaymentMethod::from((
                card.clone(),
                None,
            )))),
            None => match req.payment_method_data.clone() {
                Some(api_models::payment_methods::PaymentMethodCreateData::BankDebit(
                    bank_debit,
                )) => Some(PaymentMethodsData::BankDebit(
                    api_models::payment_methods::BankDebitDetailsPaymentMethod::AchBankDebit {
                        masked_account_number: bank_debit.get_masked_account_number(),
                        masked_routing_number: bank_debit.get_masked_routing_number(),
                        bank_account_holder_name: bank_debit.get_bank_account_holder_name(),
                        bank_name: None,
                        bank_type: bank_debit.get_bank_type(),
                        bank_holder_type: bank_debit.get_bank_holder_type(),
                    },
                )),
                _ => None,
            },
        };

        let key_manager_state = self.state.into();
        let pm_data_encrypted: crypto::OptionalEncryptableValue = pm_card_details
            .clone()
            .async_map(|pm_card| {
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    key_store,
                    pm_card,
                    type_name!(payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt payment method data")?;

        self.create_payment_method(
            req,
            customer_id,
            &resp.payment_method_id,
            locker_id,
            merchant_id,
            pm_metadata,
            customer_acceptance,
            pm_data_encrypted,
            connector_mandate_details,
            None,
            network_transaction_id,
            payment_method_billing_address,
            None,
            resp.card.clone().and_then(|card| {
                card.card_network
                    .map(|card_network| card_network.to_string())
            }),
            network_token_requestor_reference_id,
            network_token_locker_id,
            network_token_payment_method_data,
            vault_source_details,
            None,
            locker_fingerprint_id,
            initiator,
        )
        .await
    }

    #[cfg(feature = "v2")]
    #[allow(clippy::too_many_arguments)]
    async fn insert_payment_method(
        &self,
        resp: &api::PaymentMethodResponse,
        req: &api::PaymentMethodCreate,
        key_store: &domain::MerchantKeyStore,
        merchant_id: &id_type::MerchantId,
        customer_id: &id_type::CustomerId,
        pm_metadata: Option<serde_json::Value>,
        customer_acceptance: Option<serde_json::Value>,
        locker_id: Option<String>,
        connector_mandate_details: Option<serde_json::Value>,
        network_transaction_id: Option<String>,
        payment_method_billing_address: Option<Encryption>,
    ) -> errors::RouterResult<domain::PaymentMethod> {
        todo!()
    }

    #[cfg(all(feature = "payouts", feature = "v1"))]
    async fn add_bank_to_locker(
        &self,
        req: api::PaymentMethodCreate,
        key_store: &domain::MerchantKeyStore,
        bank: &api::BankPayout,
        customer_id: &id_type::CustomerId,
    ) -> errors::CustomResult<
        (
            domain::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        let key = key_store.key.get_inner().peek();
        let payout_method_data = api::PayoutMethodData::Bank(bank.clone());
        let key_manager_state: KeyManagerState = self.state.into();
        let enc_data = async {
            serde_json::to_value(payout_method_data.to_owned())
                .map_err(|err| {
                    logger::error!("Error while encoding payout method data: {err:?}");
                    errors::VaultError::SavePaymentMethodFailed
                })
                .change_context(errors::VaultError::SavePaymentMethodFailed)
                .attach_printable("Unable to encode payout method data")
                .ok()
                .map(|v| {
                    let secret: Secret<String> = Secret::new(v.to_string());
                    secret
                })
                .async_lift(|inner| async {
                    domain::types::crypto_operation(
                        &key_manager_state,
                        type_name!(payment_method::PaymentMethod),
                        domain::types::CryptoOperation::EncryptOptional(inner),
                        Identifier::Merchant(key_store.merchant_id.clone()),
                        key,
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
        }
        .await
        .change_context(errors::VaultError::SavePaymentMethodFailed)
        .attach_printable("Failed to encrypt payout method data")?
        .map(Encryption::from)
        .map(|e| e.into_inner())
        .map_or(Err(errors::VaultError::SavePaymentMethodFailed), |e| {
            Ok(hex::encode(e.peek()))
        })?;

        let payload =
            payment_methods::StoreLockerReq::LockerGeneric(payment_methods::StoreGenericReq {
                merchant_id: self.provider.get_account().get_id().to_owned(),
                merchant_customer_id: customer_id.to_owned(),
                enc_data,
                ttl: self.state.conf.locker.ttl_for_storage_in_secs,
            });
        let store_resp = add_card_to_vault(self.state, &payload, customer_id).await?;
        let payment_method_resp = payment_methods::mk_add_bank_response_hs(
            bank.clone(),
            store_resp.card_reference,
            req,
            self.provider.get_account().get_id(),
        );
        Ok((payment_method_resp, store_resp.duplication_check))
    }

    #[cfg(all(feature = "payouts", feature = "v1"))]
    async fn add_bank_transfer_to_locker(
        &self,
        req: api::PaymentMethodCreate,
        key_store: &domain::MerchantKeyStore,
        bank: &api::BankTransferPayout,
        customer_id: &id_type::CustomerId,
    ) -> errors::CustomResult<
        (
            domain::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        let key = key_store.key.get_inner().peek();
        let payout_method_data = api::PayoutMethodData::BankTransfer(bank.clone());
        let key_manager_state: KeyManagerState = self.state.into();
        let enc_data = async {
            serde_json::to_value(payout_method_data.to_owned())
                .map_err(|err| {
                    logger::error!("Error while encoding payout method data: {err:?}");
                    errors::VaultError::SavePaymentMethodFailed
                })
                .change_context(errors::VaultError::SavePaymentMethodFailed)
                .attach_printable("Unable to encode payout method data")
                .ok()
                .map(|v| {
                    let secret: Secret<String> = Secret::new(v.to_string());
                    secret
                })
                .async_lift(|inner| async {
                    domain::types::crypto_operation(
                        &key_manager_state,
                        type_name!(payment_method::PaymentMethod),
                        domain::types::CryptoOperation::EncryptOptional(inner),
                        Identifier::Merchant(key_store.merchant_id.clone()),
                        key,
                    )
                    .await
                    .and_then(|val| val.try_into_optionaloperation())
                })
                .await
        }
        .await
        .change_context(errors::VaultError::SavePaymentMethodFailed)
        .attach_printable("Failed to encrypt payout method data")?
        .map(Encryption::from)
        .map(|e| e.into_inner())
        .map_or(Err(errors::VaultError::SavePaymentMethodFailed), |e| {
            Ok(hex::encode(e.peek()))
        })?;

        let payload =
            payment_methods::StoreLockerReq::LockerGeneric(payment_methods::StoreGenericReq {
                merchant_id: self.provider.get_account().get_id().to_owned(),
                merchant_customer_id: customer_id.to_owned(),
                enc_data,
                ttl: self.state.conf.locker.ttl_for_storage_in_secs,
            });
        let store_resp = add_card_to_vault(self.state, &payload, customer_id).await?;
        let bank_data: api::BankPayout = bank.to_owned().into();
        let payment_method_resp = payment_methods::mk_add_bank_response_hs(
            bank_data.clone(),
            store_resp.card_reference,
            req,
            self.provider.get_account().get_id(),
        );
        Ok((payment_method_resp, store_resp.duplication_check))
    }

    #[cfg(feature = "v1")]
    async fn add_bank_debit_to_locker(
        &self,
        req: api::PaymentMethodCreate,
        bank_debit_data: api_models::payment_methods::BankDebitDetail,
        key_store: &domain::MerchantKeyStore,
        customer_id: &id_type::CustomerId,
        key: Option<String>,
    ) -> errors::CustomResult<
        (
            domain::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        let should_trigger_fingerprint_migration =
            payment_method_utils::get_should_trigger_fingerprint_migration(
                self.state,
                Some(customer_id),
                self.provider.get_provider_merchant_id(),
            )
            .await;

        let pmd = hyperswitch_domain_models::vault::PaymentMethodVaultingData::from(
            api_models::payment_methods::PaymentMethodCreateData::BankDebit(bank_debit_data)
                .clone(),
        );

        let payload = encode_vault_fingerprint_request(
            should_trigger_fingerprint_migration,
            key_store.merchant_id.clone(),
            customer_id.to_owned(),
            &pmd,
            key,
        )?;

        let resp =
            vault::call_to_vault::<pm_types::GetVaultFingerprint>(self.state, payload, None, None)
                .await
                .change_context(errors::VaultError::VaultAPIError)
                .attach_printable("Call to vault failed")?;

        let fingerprint_resp: pm_types::VaultFingerprintResponse = resp
            .parse_struct("VaultFingerprintResponse")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse data into VaultFingerprintResponse")?;

        let fingerprint_id = fingerprint_resp.fingerprint_id.clone();

        let existing_pm = self
            .state
            .store
            .find_payment_method_by_fingerprint_id(key_store, &fingerprint_id)
            .await;

        if let Ok(existing_payment_method) = existing_pm {
            let bank_debit_locker_id = existing_payment_method
                .locker_id
                .clone()
                .ok_or(errors::VaultError::MissingRequiredField {
                    field_name: "locker_id".into(),
                })
                .attach_printable(
                    "Payment Method with the fingerprint already exists but is missing locker_id",
                )?;

            let payment_method_resp = payment_methods::mk_add_bank_debit_response_hs(
                bank_debit_locker_id,
                req,
                self.provider.get_account().get_id(),
                fingerprint_id,
            );

            Ok((
                payment_method_resp,
                Some(payment_methods::DataDuplicationCheck::Duplicated),
            ))
        } else {
            // The merchant_id should belong to the Provider
            let payload = encode_add_vault_request(
                should_trigger_fingerprint_migration,
                key_store.merchant_id.clone(),
                customer_id,
                pmd,
                self.state.conf.locker.ttl_for_storage_in_secs,
                None,
            )?;

            let query_params = Some(pm_types::VaultQueryParam::from(pm_types::WriteMode::Insert));

            let resp =
                vault::call_to_vault::<pm_types::AddVault>(self.state, payload, query_params, None)
                    .await
                    .change_context(errors::VaultError::VaultAPIError)
                    .attach_printable("Call to vault failed")?;

            let vault_id = parse_add_vault_response(should_trigger_fingerprint_migration, resp)?;

            let payment_method_resp = payment_methods::mk_add_bank_debit_response_hs(
                vault_id.get_string_repr().to_owned(),
                req,
                self.provider.get_account().get_id(),
                fingerprint_id,
            );

            Ok((payment_method_resp, None))
        }
    }

    #[cfg(feature = "v1")]
    async fn add_wallet_to_locker(
        &self,
        req: api::PaymentMethodCreate,
        wallet_data: api_models::payment_methods::WalletDetail,
        key_store: &domain::MerchantKeyStore,
        customer_id: &id_type::CustomerId,
        key: Option<String>,
    ) -> errors::CustomResult<
        (
            domain::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        let should_trigger_fingerprint_migration =
            payment_method_utils::get_should_trigger_fingerprint_migration(
                self.state,
                Some(customer_id),
                self.provider.get_provider_merchant_id(),
            )
            .await;

        let pmd = hyperswitch_domain_models::vault::PaymentMethodVaultingData::from(
            api_models::payment_methods::PaymentMethodCreateData::Wallet(wallet_data).clone(),
        );

        let payload = encode_vault_fingerprint_request(
            should_trigger_fingerprint_migration,
            key_store.merchant_id.clone(),
            customer_id.to_owned(),
            &pmd,
            key,
        )?;

        let resp =
            vault::call_to_vault::<pm_types::GetVaultFingerprint>(self.state, payload, None, None)
                .await
                .change_context(errors::VaultError::VaultAPIError)
                .attach_printable("Call to vault failed")?;

        let fingerprint_resp: pm_types::VaultFingerprintResponse = resp
            .parse_struct("VaultFingerprintResponse")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse data into VaultFingerprintResponse")?;

        let fingerprint_id = fingerprint_resp.fingerprint_id.clone();

        let existing_pm = self
            .state
            .store
            .find_payment_method_by_fingerprint_id(key_store, &fingerprint_id)
            .await;

        if let Ok(existing_payment_method) = existing_pm {
            let wallet_locker_id = existing_payment_method
                .locker_id
                .clone()
                .ok_or(errors::VaultError::MissingRequiredField {
                    field_name: "locker_id".into(),
                })
                .attach_printable(
                    "Payment Method with the fingerprint already exists but is missing locker_id",
                )?;

            let payment_method_resp = payment_methods::mk_add_wallet_response_hs(
                wallet_locker_id,
                req,
                self.provider.get_account().get_id(),
                fingerprint_id,
            );

            Ok((
                payment_method_resp,
                Some(payment_methods::DataDuplicationCheck::Duplicated),
            ))
        } else {
            let payload = encode_add_vault_request(
                should_trigger_fingerprint_migration,
                key_store.merchant_id.clone(),
                customer_id,
                pmd,
                self.state.conf.locker.ttl_for_storage_in_secs,
                None,
            )?;

            let query_params = Some(pm_types::VaultQueryParam::from(pm_types::WriteMode::Insert));

            let resp =
                vault::call_to_vault::<pm_types::AddVault>(self.state, payload, query_params, None)
                    .await
                    .change_context(errors::VaultError::VaultAPIError)
                    .attach_printable("Call to vault failed")?;

            let vault_id = parse_add_vault_response(should_trigger_fingerprint_migration, resp)?;

            let payment_method_resp = payment_methods::mk_add_wallet_response_hs(
                vault_id.get_string_repr().to_owned(),
                req,
                self.provider.get_account().get_id(),
                fingerprint_id,
            );

            Ok((payment_method_resp, None))
        }
    }

    #[cfg(feature = "v1")]
    async fn add_bank_redirect_to_locker(
        &self,
        req: api::PaymentMethodCreate,
        bank_redirect_data: api_models::payment_methods::BankRedirectData,
        key_store: &domain::MerchantKeyStore,
        customer_id: &id_type::CustomerId,
    ) -> errors::CustomResult<
        (
            domain::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        let pmd = hyperswitch_domain_models::vault::PaymentMethodVaultingData::from(
            api_models::payment_methods::PaymentMethodCreateData::BankRedirect(bank_redirect_data)
                .clone(),
        );

        let data = serde_json::to_string(&pmd)
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode Vaulting data to string")?;

        let payload = pm_types::VaultFingerprintRequest {
            key: hyperswitch_domain_models::vault::V1VaultEntityId::new(
                // The merchant_id should belong to the Provider
                key_store.merchant_id.clone(),
                customer_id.to_owned(),
            ),
            data,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultFingerprintRequest")?;

        let resp =
            vault::call_to_vault::<pm_types::GetVaultFingerprint>(self.state, payload, None, None)
                .await
                .change_context(errors::VaultError::VaultAPIError)
                .attach_printable("Call to vault failed")?;

        let fingerprint_resp: pm_types::VaultFingerprintResponse = resp
            .parse_struct("VaultFingerprintResponse")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse data into VaultFingerprintResponse")?;

        let fingerprint_id = fingerprint_resp.fingerprint_id.clone();

        let existing_pm = self
            .state
            .store
            .find_payment_method_by_fingerprint_id(key_store, &fingerprint_id)
            .await;

        if let Ok(existing_payment_method) = existing_pm {
            let bank_redirect_locker_id = existing_payment_method
                .locker_id
                .clone()
                .ok_or(errors::VaultError::MissingRequiredField {
                    field_name: "locker_id".into(),
                })
                .attach_printable(
                    "Payment Method with the fingerprint already exists but is missing locker_id",
                )?;

            let payment_method_resp = payment_methods::mk_add_bank_debit_response_hs(
                bank_redirect_locker_id,
                req,
                self.provider.get_account().get_id(),
                fingerprint_id,
            );

            Ok((
                payment_method_resp,
                Some(payment_methods::DataDuplicationCheck::Duplicated),
            ))
        } else {
            // The merchant_id should belong to the Provider
            let payload = pm_types::AddVaultRequest {
                entity_id: hyperswitch_domain_models::vault::V1VaultEntityId::new(
                    key_store.merchant_id.clone(),
                    customer_id.to_owned(),
                ),
                vault_id: domain::VaultId::generate(common_utils::generate_uuid_v7().to_string()),
                data: pmd,
                ttl: self.state.conf.locker.ttl_for_storage_in_secs,
            }
            .encode_to_vec()
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode AddVaultRequest")?;

            let query_params = Some(pm_types::VaultQueryParam::from(pm_types::WriteMode::Insert));

            let resp =
                vault::call_to_vault::<pm_types::AddVault>(self.state, payload, query_params, None)
                    .await
                    .change_context(errors::VaultError::VaultAPIError)
                    .attach_printable("Call to vault failed")?;

            let stored_pm_resp: pm_types::InternalAddVaultResponse = resp
                .parse_struct("InternalAddVaultResponse")
                .change_context(errors::VaultError::ResponseDeserializationFailed)
                .attach_printable("Failed to parse data into AddVaultResponse")?;

            let payment_method_resp = payment_methods::mk_add_bank_debit_response_hs(
                stored_pm_resp.vault_id.get_string_repr().to_owned(),
                req,
                self.provider.get_account().get_id(),
                fingerprint_id,
            );

            Ok((payment_method_resp, None))
        }
    }

    /// The response will be the tuple of PaymentMethodResponse and the duplication check of payment_method
    #[cfg(feature = "v1")]
    async fn add_card_to_locker(
        &self,
        req: api::PaymentMethodCreate,
        card: &api::CardDetail,
        customer_id: &id_type::CustomerId,
        card_reference: Option<&str>,
    ) -> errors::CustomResult<
        (
            domain::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        metrics::STORED_TO_LOCKER.add(1, &[]);
        let add_card_to_hs_resp = Box::pin(common_utils::metrics::utils::record_operation_time(
            async {
                self.add_card_hs(req.clone(), card, customer_id, card_reference)
                    .await
                    .inspect_err(|_| {
                        metrics::CARD_LOCKER_FAILURES.add(
                            1,
                            router_env::metric_attributes!(
                                ("locker", "rust"),
                                ("operation", "add")
                            ),
                        );
                    })
            },
            &metrics::CARD_ADD_TIME,
            router_env::metric_attributes!(("locker", "rust")),
        ))
        .await?;

        logger::debug!("card added to hyperswitch-card-vault");
        Ok(add_card_to_hs_resp)
    }

    async fn delete_card_from_locker(
        &self,
        customer_id: &id_type::CustomerId,
        merchant_id: &id_type::MerchantId,
        card_reference: &str,
    ) -> errors::RouterResult<payment_methods::DeleteCardResp> {
        metrics::DELETE_FROM_LOCKER.add(1, &[]);

        Box::pin(common_utils::metrics::utils::record_operation_time(
            async move {
                delete_card_from_vault(self.state, customer_id, merchant_id, card_reference)
                    .await
                    .inspect_err(|_| {
                        metrics::CARD_LOCKER_FAILURES.add(
                            1,
                            router_env::metric_attributes!(
                                ("locker", "rust"),
                                ("operation", "delete")
                            ),
                        );
                    })
            },
            &metrics::CARD_DELETE_TIME,
            &[],
        ))
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed while deleting card from locker")
    }
    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn add_card_hs(
        &self,
        req: api::PaymentMethodCreate,
        card: &api::CardDetail,
        customer_id: &id_type::CustomerId,
        card_reference: Option<&str>,
    ) -> errors::CustomResult<
        (
            hyperswitch_domain_models::payment_methods::PaymentMethodResponse,
            Option<payment_methods::DataDuplicationCheck>,
        ),
        errors::VaultError,
    > {
        let payload = payment_methods::StoreLockerReq::LockerCard(payment_methods::StoreCardReq {
            merchant_id: self.provider.get_account().get_id().to_owned(),
            merchant_customer_id: customer_id.to_owned(),
            requestor_card_reference: card_reference.map(str::to_string),
            card: Card {
                card_number: card.card_number.to_owned(),
                name_on_card: card.card_holder_name.to_owned(),
                card_exp_month: card.card_exp_month.to_owned(),
                card_exp_year: card.card_exp_year.to_owned(),
                card_brand: card.card_network.as_ref().map(ToString::to_string),
                card_isin: None,
                nick_name: card.nick_name.as_ref().map(Secret::peek).cloned(),
            },
            ttl: self.state.conf.locker.ttl_for_storage_in_secs,
        });

        let store_card_payload = add_card_to_vault(self.state, &payload, customer_id).await?;

        let payment_method_resp = payment_methods::mk_add_card_response_hs(
            card.clone(),
            store_card_payload.card_reference,
            req,
            self.provider.get_account().get_id(),
        );
        Ok((payment_method_resp, store_card_payload.duplication_check))
    }

    #[cfg(feature = "v1")]
    async fn get_card_details_with_locker_fallback(
        &self,
        pm: &domain::PaymentMethod,
    ) -> errors::RouterResult<Option<api::CardDetailFromLocker>> {
        let card_decrypted = pm
            .payment_method_data
            .clone()
            .map(|x| x.into_inner().expose())
            .and_then(|v| serde_json::from_value::<PaymentMethodsData>(v).ok())
            .and_then(|pmd| match pmd {
                PaymentMethodsData::Card(crd) => Some(api::CardDetailFromLocker::from(crd)),
                _ => None,
            });

        Ok(if let Some(mut crd) = card_decrypted {
            crd.scheme.clone_from(&pm.scheme);
            Some(crd)
        } else {
            logger::debug!(
                "Getting card details from locker as it is not found in payment methods table"
            );
            Some(Box::pin(get_card_details_from_locker(self.state, pm)).await?)
        })
    }

    #[cfg(feature = "v1")]
    async fn get_card_details_without_locker_fallback(
        &self,
        pm: &domain::PaymentMethod,
    ) -> errors::RouterResult<api::CardDetailFromLocker> {
        let card_decrypted = pm
            .payment_method_data
            .clone()
            .map(|x| x.into_inner().expose())
            .and_then(|v| serde_json::from_value::<PaymentMethodsData>(v).ok())
            .and_then(|pmd| match pmd {
                PaymentMethodsData::Card(crd) => Some(api::CardDetailFromLocker::from(crd)),
                _ => None,
            });

        Ok(if let Some(mut crd) = card_decrypted {
            crd.scheme.clone_from(&pm.scheme);
            crd
        } else {
            logger::debug!(
                "Getting card details from locker as it is not found in payment methods table"
            );
            Box::pin(get_card_details_from_locker(self.state, pm)).await?
        })
    }

    #[cfg(feature = "v1")]
    async fn set_default_payment_method(
        &self,
        merchant_id: &id_type::MerchantId,
        customer_id: &id_type::CustomerId,
        payment_method_id: String,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResponse<api_models::payment_methods::CustomerDefaultPaymentMethodResponse>
    {
        let db = &*self.state.store;
        // check for the customer
        // TODO: customer need not be checked again here, this function can take an optional customer and check for existence of customer based on the optional value
        let use_merchant_reference_id =
            payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
                self.state,
                self.provider,
                Some(customer_id),
            )
            .await;
        let customer = db
            .find_customer_by_customer_id_merchant_id(
                customer_id,
                merchant_id,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
                use_merchant_reference_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)?;
        // check for the presence of payment_method
        let payment_method = db
            .find_payment_method(
                self.provider.get_key_store(),
                &payment_method_id,
                self.provider.get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;
        let pm = payment_method
            .get_payment_method_type()
            .get_required_value("payment_method")?;

        let pm_customer_id = payment_method
            .customer_id
            .clone()
            .get_required_value("customer_id")?;

        utils::when(
            &pm_customer_id != customer_id || payment_method.merchant_id != *merchant_id,
            || {
                Err(errors::ApiErrorResponse::PreconditionFailed {
                    message: "The payment_method_id is not valid".to_string(),
                })
            },
        )?;

        utils::when(
            Some(payment_method_id.clone()) == customer.default_payment_method_id,
            || {
                Err(errors::ApiErrorResponse::PreconditionFailed {
                    message: "Payment Method is already set as default".to_string(),
                })
            },
        )?;

        let customer_id = customer.get_id().clone();

        let customer_update = CustomerUpdate::UpdateDefaultPaymentMethod {
            default_payment_method_id: Some(Some(payment_method_id.to_owned())),
            last_modified_by: initiator
                .and_then(|initiator| initiator.to_created_by())
                .map(|last_modified_by| last_modified_by.to_string()),
        };
        // update the db with the default payment method id

        let updated_customer_details = db
            .update_customer_by_customer_id_merchant_id(
                customer_id.to_owned(),
                merchant_id.to_owned(),
                customer,
                customer_update,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update the default payment method id for the customer")?;

        let resp = api_models::payment_methods::CustomerDefaultPaymentMethodResponse {
            default_payment_method_id: updated_customer_details.default_payment_method_id,
            customer_id,
            payment_method_type: payment_method.get_payment_method_subtype(),
            payment_method: pm,
        };

        Ok(services::ApplicationResponse::Json(resp))
    }

    #[cfg(feature = "v2")]
    async fn set_default_payment_method(
        &self,
        merchant_id: &id_type::MerchantId,
        customer_id: &id_type::GlobalCustomerId,
        payment_method_id: &id_type::GlobalPaymentMethodId,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResponse<api_models::payment_methods::CustomerDefaultPaymentMethodResponse>
    {
        let db = &*self.state.store;
        // check for the customer
        // TODO: customer need not be checked again here, this function can take an optional customer and check for existence of customer based on the optional value
        let customer = db
            .find_customer_by_global_id_merchant_id(
                customer_id,
                merchant_id,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)?;

        // check for the presence of payment_method
        let payment_method = db
            .find_payment_method(
                self.provider.get_key_store(),
                payment_method_id,
                self.provider.get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;

        let pm = payment_method
            .get_payment_method_type()
            .get_required_value("payment_method")?;

        let pm_customer_id = payment_method
            .customer_id
            .clone()
            .get_required_value("customer_id")?;

        utils::when(
            &pm_customer_id != customer_id || payment_method.merchant_id != *merchant_id,
            || {
                Err(errors::ApiErrorResponse::PreconditionFailed {
                    message: "The payment_method_id is not valid".to_string(),
                })
            },
        )?;

        utils::when(
            payment_method.status != common_enums::PaymentMethodStatus::Active,
            || {
                Err(errors::ApiErrorResponse::PreconditionFailed {
                    message: "The payment_method is not active".to_string(),
                })
            },
        )?;

        utils::when(
            Some(payment_method_id.clone()) == customer.default_payment_method_id,
            || {
                Err(errors::ApiErrorResponse::PreconditionFailed {
                    message: "Payment Method is already set as default".to_string(),
                })
            },
        )?;

        let customer_id = customer.id.clone();

        let customer_update = CustomerUpdate::UpdateDefaultPaymentMethod {
            default_payment_method_id: Some(Some(payment_method_id.to_owned())),
            last_modified_by: initiator
                .and_then(|initiator| initiator.to_created_by())
                .map(|last_modified_by| last_modified_by.to_string()),
        };
        // update the db with the default payment method id

        let updated_customer_details = db
            .update_customer_by_global_id(
                &customer_id,
                customer,
                customer_update,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update the default payment method id for the customer")?;

        let resp = api_models::payment_methods::CustomerDefaultPaymentMethodResponse {
            default_payment_method_id: updated_customer_details.default_payment_method_id,
            customer_id,
            payment_method_subtype: payment_method.get_payment_method_subtype(),
            payment_method_type: pm,
        };

        Ok(services::ApplicationResponse::Json(resp))
    }

    #[cfg(feature = "v1")]
    async fn add_payment_method_status_update_task(
        &self,
        payment_method: &domain::PaymentMethod,
        prev_status: common_enums::PaymentMethodStatus,
        curr_status: common_enums::PaymentMethodStatus,
        merchant_id: &id_type::MerchantId,
        initiator: Option<&domain::Initiator>,
    ) -> Result<(), sch_errors::ProcessTrackerError> {
        add_payment_method_status_update_task(
            &*self.state.store,
            payment_method,
            prev_status,
            curr_status,
            merchant_id,
            self.state.conf.application_source,
            initiator,
        )
        .await
    }

    #[cfg(feature = "v1")]
    async fn validate_merchant_connector_ids_in_connector_mandate_details(
        &self,
        key_store: &domain::MerchantKeyStore,
        connector_mandate_details: &api_models::payment_methods::CommonMandateReference,
        merchant_id: &id_type::MerchantId,
        card_network: Option<common_enums::CardNetwork>,
    ) -> errors::RouterResult<()> {
        helpers::validate_merchant_connector_ids_in_connector_mandate_details(
            self.state,
            key_store,
            connector_mandate_details,
            merchant_id,
            card_network,
        )
        .await
    }

    #[cfg(feature = "v1")]
    async fn get_card_details_from_locker(
        &self,
        pm: &domain::PaymentMethod,
    ) -> errors::RouterResult<api::CardDetailFromLocker> {
        Box::pin(get_card_details_from_locker(self.state, pm)).await
    }

    #[cfg(feature = "v1")]
    async fn retrieve_payment_method_from_vault(
        &self,
        vault_id: &domain::VaultId,
        merchant_id: &id_type::MerchantId,
        customer_id: &id_type::CustomerId,
        is_v2_pm: bool,
    ) -> errors::CustomResult<
        hyperswitch_domain_models::vault::PaymentMethodVaultingData,
        errors::VaultError,
    > {
        let should_trigger_fingerprint_migration =
            payment_method_utils::get_should_trigger_fingerprint_migration(
                self.state,
                Some(customer_id),
                self.provider.get_provider_merchant_id(),
            )
            .await;

        let payload = if !is_v2_pm {
            pm_types::VaultRetrieveRequest {
                entity_id: hyperswitch_domain_models::vault::V1VaultEntityId::new(
                    merchant_id.clone(),
                    customer_id.clone(),
                ),
                vault_id: vault_id.clone(),
            }
            .encode_to_vec()
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode VaultRetrieveRequest")?
        } else {
            encode_v2_pm_vault_retrieve_request(
                should_trigger_fingerprint_migration,
                merchant_id.clone(),
                customer_id,
                vault_id,
            )?
        };

        let resp = vault::call_to_vault::<pm_types::VaultRetrieve>(self.state, payload, None, None)
            .await
            .change_context(errors::VaultError::VaultAPIError)
            .attach_printable("Call to vault failed")?;

        let stored_pm_resp: pm_types::VaultRetrieveResponse = resp
            .parse_struct("VaultRetrieveResponse")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse data into VaultRetrieveResponse")?;

        Ok(stored_pm_resp.data)
    }

    #[cfg(feature = "v1")]
    async fn store_payment_method_in_vault(
        &self,
        merchant_id: &id_type::MerchantId,
        vault_id: &domain::VaultId,
        data: &hyperswitch_domain_models::vault::PaymentMethodVaultingData,
    ) -> errors::CustomResult<(), errors::VaultError> {
        let payload = pm_types::AddVaultRequestNew {
            entity_id: merchant_id.clone(),
            vault_id: vault_id.clone(),
            data: data.clone(),
            ttl: self.state.conf.locker.ttl_for_storage_in_secs,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode AddVaultRequest")?;

        let query_params = Some(pm_types::VaultQueryParam::from(pm_types::WriteMode::Insert));

        vault::call_to_vault::<pm_types::AddVault>(self.state, payload, query_params, None)
            .await
            .change_context(errors::VaultError::VaultAPIError)
            .attach_printable("Call to vault failed")?;

        Ok(())
    }

    #[cfg(feature = "v1")]
    async fn get_fingerprint_id_from_vault(
        &self,
        entity_id: &Option<String>,
        fingerprint_data: &hyperswitch_domain_models::vault::FingerprintData,
        fingerprint_id: String,
    ) -> errors::CustomResult<String, errors::VaultError> {
        let entity_id = entity_id
            .to_owned()
            .get_required_value("Customer key")
            .change_context(errors::VaultError::MissingRequiredField {
                field_name: "Customer key".into(),
            })
            .attach_printable("entity_id is required to get fingerprint id from vault")?;

        let data = serde_json::to_string(fingerprint_data)
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode fingerprint data")?;

        let payload = pm_types::VaultFingerprintRequestNew {
            key: entity_id,
            data,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultFingerprintRequestNew")?;

        let resp = vault::call_to_vault::<pm_types::GetVaultFingerprint>(
            self.state,
            payload,
            None,
            Some(HashMap::from([(
                crate::headers::X_FINGERPRINT_ID.to_string(),
                fingerprint_id.to_string(),
            )])),
        )
        .await
        .change_context(errors::VaultError::VaultAPIError)
        .attach_printable("Call to vault failed")?;

        let fingerprint_resp: pm_types::VaultFingerprintResponse = resp
            .parse_struct("VaultFingerprintResponse")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse VaultFingerprintResponse")?;

        Ok(fingerprint_resp.fingerprint_id)
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn retrieve_payment_method(
        &self,
        pm: api::PaymentMethodId,
    ) -> errors::RouterResponse<api::PaymentMethodResponse> {
        let db = self.state.store.as_ref();
        let pm = db
            .find_payment_method(
                self.provider.get_key_store(),
                &pm.payment_method_id,
                self.provider.get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;

        if pm.merchant_id != *self.provider.get_account().get_id() {
            Err(errors::ApiErrorResponse::PaymentMethodNotFound)?
        }

        let (card, locker_metadata) =
            if pm.get_payment_method_type() == Some(enums::PaymentMethod::Card) {
                let (card_detail, locker_metadata) = if self.state.conf.locker.locker_enabled {
                    let locker_card_response = Box::pin(get_card_from_locker(
                        self.state,
                        &pm.customer_id.clone().get_required_value("customer_id")?,
                        &pm.merchant_id,
                        pm.locker_id.as_ref().unwrap_or(&pm.payment_method_id),
                    ))
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Error getting card from card vault")?;

                    (
                        payment_methods::get_card_detail(&pm, locker_card_response.get_card())
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Failed while getting card details from locker")?,
                        locker_card_response.get_metadata(),
                    )
                } else {
                    (
                        self.get_card_details_without_locker_fallback(&pm).await?,
                        None,
                    )
                };
                (Some(card_detail), locker_metadata)
            } else {
                (None, None)
            };
        Ok(services::ApplicationResponse::Json(
            api::PaymentMethodResponse {
                merchant_id: pm.merchant_id.clone(),
                customer_id: pm.customer_id.clone(),
                payment_method_id: pm.payment_method_id.clone(),
                payment_method: pm.get_payment_method_type(),
                payment_method_type: pm.get_payment_method_subtype(),
                #[cfg(feature = "payouts")]
                bank_transfer: None,
                card,
                // merge payload metadata with pm metadata
                metadata: pm.get_payment_method_metadata(locker_metadata),
                created: Some(pm.created_at),
                recurring_enabled: Some(false),
                installment_payment_enabled: Some(false),
                payment_experience: Some(vec![api_models::enums::PaymentExperience::RedirectToUrl]),
                last_used_at: Some(pm.last_used_at),
                client_secret: pm.client_secret,
            },
        ))
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn delete_payment_method(
        &self,
        pm_id: api::PaymentMethodId,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResponse<api::PaymentMethodDeleteResponse> {
        let db = self.state.store.as_ref();
        let key = db
            .find_payment_method(
                self.provider.get_key_store(),
                pm_id.payment_method_id.as_str(),
                self.provider.get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;

        if key.merchant_id != *self.provider.get_account().get_id() {
            Err(errors::ApiErrorResponse::PaymentMethodNotFound)?
        }

        let customer_id = key.customer_id.clone().get_required_value("customer_id")?;

        let use_merchant_reference_id =
            payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
                self.state,
                self.provider,
                Some(&customer_id),
            )
            .await;
        let customer = db
            .find_customer_by_customer_id_merchant_id(
                &customer_id,
                self.provider.get_account().get_id(),
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
                use_merchant_reference_id,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Customer not found for the payment method")?;

        if key.get_payment_method_type() == Some(enums::PaymentMethod::Card) {
            let response = self
                .delete_card_from_locker(
                    &customer_id,
                    &key.merchant_id,
                    key.locker_id.as_ref().unwrap_or(&key.payment_method_id),
                )
                .await?;

            if let Some(network_token_ref_id) = key.network_token_requestor_reference_id {
                let resp =
                    network_tokenization::delete_network_token_from_locker_and_token_service(
                        self.state,
                        &customer_id,
                        &key.merchant_id,
                        key.payment_method_id.clone(),
                        key.network_token_locker_id,
                        network_token_ref_id,
                        self.provider,
                    )
                    .await?;

                if resp.status == "Ok" {
                    logger::info!("Token From locker deleted Successfully!");
                } else {
                    logger::error!("Error: Deleting Token From Locker!\n{:#?}", resp);
                }
            }

            if response.status == "Ok" {
                logger::info!("Card From locker deleted Successfully!");
            } else {
                logger::error!("Error: Deleting Card From Locker!\n{:#?}", response);
                Err(errors::ApiErrorResponse::InternalServerError)?
            }
        }

        db.delete_payment_method_by_merchant_id_payment_method_id(
            self.provider.get_key_store(),
            self.provider.get_account().get_id(),
            pm_id.payment_method_id.as_str(),
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;

        if customer.default_payment_method_id.as_ref() == Some(&pm_id.payment_method_id) {
            let customer_update = CustomerUpdate::UpdateDefaultPaymentMethod {
                default_payment_method_id: Some(None),
                last_modified_by: initiator
                    .as_ref()
                    .and_then(|initiator| initiator.to_created_by())
                    .map(|last_modified_by| last_modified_by.to_string()),
            };
            db.update_customer_by_customer_id_merchant_id(
                customer_id,
                key.merchant_id,
                customer,
                customer_update,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update the default payment method id for the customer")?;
        };

        Ok(services::ApplicationResponse::Json(
            api::PaymentMethodDeleteResponse {
                payment_method_id: key.payment_method_id.clone(),
                deleted: true,
            },
        ))
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn add_payment_method(
        &self,
        req: &api::PaymentMethodCreate,
        initiator: Option<&domain::Initiator>,
    ) -> errors::RouterResponse<api::PaymentMethodResponse> {
        req.validate()?;
        let db = &*self.state.store;
        let merchant_id = self.provider.get_account().get_id();
        let customer_id = req.customer_id.clone().get_required_value("customer_id")?;
        let payment_method = req.payment_method.get_required_value("payment_method")?;
        let key_manager_state = self.state.into();
        let payment_method_billing_address: Option<Encryptable<Secret<serde_json::Value>>> = req
            .billing
            .clone()
            .async_map(|billing| {
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    self.provider.get_key_store(),
                    billing,
                    type_name!(payment_method::PaymentMethod),
                )
            })
            .await
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to encrypt Payment method billing address")?;

        let connector_mandate_details = req
            .connector_mandate_details
            .clone()
            .map(serde_json::to_value)
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)?;

        let use_merchant_reference_id =
            payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
                self.state,
                self.provider,
                Some(&customer_id),
            )
            .await;
        let customer_obj = db
            .find_customer_by_customer_id_merchant_id(
                &customer_id,
                merchant_id,
                self.provider.get_key_store(),
                self.provider.get_account().storage_scheme,
                use_merchant_reference_id,
            )
            .await
            .change_context(errors::ApiErrorResponse::CustomerNotFound)
            .attach_printable("Customer not found in db")?;

        let response = match payment_method {
            #[cfg(feature = "payouts")]
            api_enums::PaymentMethod::BankTransfer => {
                match (req.bank_transfer.clone(), req.bank_transfer_data.clone()) {
                    (Some(bank), _) => self
                        .add_bank_to_locker(
                            req.clone(),
                            self.provider.get_key_store(),
                            &bank,
                            &customer_id,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Add PaymentMethod Failed"),
                    (None, Some(bank)) => self
                        .add_bank_transfer_to_locker(
                            req.clone(),
                            self.provider.get_key_store(),
                            &bank,
                            &customer_id,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Add PaymentMethod Failed"),
                    _ => Ok(self.store_default_payment_method(
                        req,
                        customer_obj.get_id(),
                        merchant_id,
                    )),
                }
            }
            api_enums::PaymentMethod::Card => match req.card.clone() {
                Some(card) => {
                    let mut card_details = card;
                    card_details = helpers::populate_bin_details_for_payment_method_create(
                        card_details.clone(),
                        db.get_payment_methods_store(),
                    )
                    .await;
                    helpers::validate_card_expiry(
                        &card_details.card_exp_month,
                        &card_details.card_exp_year,
                    )?;
                    Box::pin(self.add_card_to_locker(
                        req.clone(),
                        &card_details,
                        &customer_id,
                        None,
                    ))
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Add Card Failed")
                }
                _ => Ok(self.store_default_payment_method(req, customer_obj.get_id(), merchant_id)),
            },
            api_enums::PaymentMethod::BankDebit => match req.payment_method_data.clone() {
                Some(api_models::payment_methods::PaymentMethodCreateData::BankDebit(
                    bank_debit_data,
                )) => Box::pin(
                    self.add_bank_debit_to_locker(
                        req.clone(),
                        bank_debit_data,
                        self.provider.get_key_store(),
                        &customer_id,
                        customer_obj
                            .get_global_id()
                            .map(|id| id.get_string_repr().to_owned()),
                    ),
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Add BankDebit Failed"),
                _ => Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "PaymentMethodData does not match PaymentMethod".to_string(),
                })?,
            },
            _ => Ok(self.store_default_payment_method(req, customer_obj.get_id(), merchant_id)),
        };

        let (mut resp, duplication_check) = response?;

        match duplication_check {
            Some(duplication_check) => match duplication_check {
                payment_methods::DataDuplicationCheck::Duplicated => {
                    let existing_pm = self
                        .get_or_insert_payment_method(
                            req.clone(),
                            &mut resp,
                            &customer_id,
                            self.provider.get_key_store(),
                            initiator,
                        )
                        .await?;

                    resp.client_secret = existing_pm.client_secret;
                }
                payment_methods::DataDuplicationCheck::MetaDataChanged => {
                    if let Some(card) = req.card.clone() {
                        let existing_pm = self
                            .get_or_insert_payment_method(
                                req.clone(),
                                &mut resp,
                                &customer_id,
                                self.provider.get_key_store(),
                                initiator,
                            )
                            .await?;

                        let client_secret = existing_pm.client_secret.clone();

                        self.delete_card_from_locker(
                            &customer_id,
                            merchant_id,
                            existing_pm
                                .locker_id
                                .as_ref()
                                .unwrap_or(&existing_pm.payment_method_id),
                        )
                        .await?;

                        let add_card_resp = self
                            .add_card_hs(
                                req.clone(),
                                &card,
                                &customer_id,
                                Some(
                                    existing_pm
                                        .locker_id
                                        .as_ref()
                                        .unwrap_or(&existing_pm.payment_method_id),
                                ),
                            )
                            .await;

                        if let Err(err) = add_card_resp {
                            logger::error!(vault_err=?err);
                            db.delete_payment_method_by_merchant_id_payment_method_id(
                                self.provider.get_key_store(),
                                merchant_id,
                                &resp.payment_method_id,
                            )
                            .await
                            .to_not_found_response(
                                errors::ApiErrorResponse::PaymentMethodNotFound,
                            )?;

                            Err(report!(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable("Failed while updating card metadata changes"))?
                        };

                        let existing_pm_data = self
                            .get_card_details_without_locker_fallback(&existing_pm)
                            .await?;

                        let updated_card = Some(api::CardDetailFromLocker {
                            scheme: existing_pm.scheme.clone(),
                            last4_digits: Some(card.card_number.get_last4()),
                            issuer_country: card
                                .card_issuing_country
                                .or(existing_pm_data.issuer_country),
                            issuer_country_code: card
                                .card_issuing_country_code
                                .or(existing_pm_data.issuer_country_code),
                            card_isin: Some(card.card_number.get_card_isin()),
                            card_number: Some(card.card_number),
                            expiry_month: Some(card.card_exp_month),
                            expiry_year: Some(card.card_exp_year),
                            card_token: None,
                            card_fingerprint: None,
                            card_holder_name: card
                                .card_holder_name
                                .or(existing_pm_data.card_holder_name),
                            nick_name: card.nick_name.or(existing_pm_data.nick_name),
                            card_network: card.card_network.or(existing_pm_data.card_network),
                            card_issuer: card.card_issuer.or(existing_pm_data.card_issuer),
                            card_type: card.card_type.or(existing_pm_data.card_type),
                            card_subtype: card.card_subtype.or(existing_pm_data.card_subtype),
                            card_segment_type: card
                                .card_segment_type
                                .or(existing_pm_data.card_segment_type),
                            funding_source: card.funding_source.or(existing_pm_data.funding_source),
                            saved_to_locker: true,
                        });

                        let updated_pmd = updated_card.as_ref().map(|card| {
                            PaymentMethodsData::Card(CardDetailsPaymentMethod::from((
                                card.clone(),
                                None,
                            )))
                        });
                        let pm_data_encrypted: Option<Encryptable<Secret<serde_json::Value>>> =
                            updated_pmd
                                .async_map(|updated_pmd| {
                                    core_utils::create_encrypted_data(
                                        &key_manager_state,
                                        self.provider.get_key_store(),
                                        updated_pmd,
                                        type_name!(payment_method::PaymentMethod),
                                    )
                                })
                                .await
                                .transpose()
                                .change_context(errors::ApiErrorResponse::InternalServerError)
                                .attach_printable("Unable to encrypt payment method data")?;

                        let pm_update = storage::PaymentMethodUpdate::PaymentMethodDataUpdate {
                            payment_method_data: pm_data_encrypted.map(Into::into),
                            last_modified_by: initiator
                                .and_then(|initiator| initiator.to_created_by())
                                .map(|last_modified_by| last_modified_by.to_string()),
                        };

                        let compat_action = super::payment_method_modular_forward_compat_action(
                            self.state,
                            &existing_pm.merchant_id,
                            &self.provider.get_account().organization_id,
                            existing_pm.customer_id.as_ref(),
                        )
                        .await;

                        db.update_payment_method(
                            self.provider.get_key_store(),
                            existing_pm,
                            pm_update,
                            self.provider.get_account().storage_scheme,
                            compat_action,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to add payment method in db")?;

                        resp.client_secret = client_secret;
                    }
                }
            },
            None => {
                let pm_metadata = resp.metadata.as_ref().map(|data| data.peek());

                let locker_id = if resp.payment_method == Some(api_enums::PaymentMethod::Card)
                    || resp.payment_method == Some(api_enums::PaymentMethod::BankTransfer)
                    || resp.payment_method == Some(api_enums::PaymentMethod::BankDebit)
                {
                    Some(resp.payment_method_id)
                } else {
                    None
                };
                resp.payment_method_id = generate_id(consts::ID_LENGTH, "pm");
                let pm = self
                    .insert_payment_method(
                        &resp,
                        req,
                        self.provider.get_key_store(),
                        merchant_id,
                        &customer_id,
                        pm_metadata.cloned(),
                        None,
                        locker_id,
                        connector_mandate_details,
                        req.network_transaction_id.clone(),
                        payment_method_billing_address,
                        None,
                        None,
                        None,
                        Default::default(), //Currently this method is used for adding payment method via PaymentMethodCreate API which doesn't support external vault. hence Default i.e. InternalVault is passed for vault source and type
                        resp.locker_fingerprint_id.clone(),
                        initiator,
                    )
                    .await?;

                resp.client_secret = pm.client_secret;
            }
        }

        let api_resp = api::PaymentMethodResponse::foreign_from(resp);

        Ok(services::ApplicationResponse::Json(api_resp))
    }
}

// -------------------------------------------------------------------------
// Helpers for migrating between v1 entity_id (merchant_id + customer_id)
// and new-style entity_id (merchant_id only).
// -------------------------------------------------------------------------

/// Encode the appropriate `AddVaultRequest` based on the migration flag.
#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub fn encode_add_vault_request(
    should_trigger_fingerprint_migration: bool,
    merchant_id: id_type::MerchantId,
    customer_id: &id_type::CustomerId,
    pmd: hyperswitch_domain_models::vault::PaymentMethodVaultingData,
    ttl: i64,
    vault_id: Option<domain::VaultId>,
) -> errors::CustomResult<Vec<u8>, errors::VaultError> {
    if should_trigger_fingerprint_migration {
        // New fingerprint migration path uses merchant-scoped vault entity ids.
        pm_types::AddVaultRequestNew {
            entity_id: merchant_id,
            vault_id: vault_id.unwrap_or_else(|| {
                domain::VaultId::generate(common_utils::generate_uuid_v7().to_string())
            }),
            data: pmd,
            ttl,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode AddVaultRequestNew")
    } else if let Some(vault_id) = vault_id {
        // Forward-compat PT reuses the existing locker id so modular reads can address the row.
        pm_types::AddCompatVaultRequest {
            entity_id: customer_id.to_owned(),
            vault_id,
            data: pmd,
            ttl,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode AddCompatVaultRequest")
    } else {
        // Legacy v1 add path keeps the original merchant-and-customer entity id shape.
        pm_types::AddVaultRequest {
            entity_id: hyperswitch_domain_models::vault::V1VaultEntityId::new(
                merchant_id,
                customer_id.to_owned(),
            ),
            vault_id: domain::VaultId::generate(common_utils::generate_uuid_v7().to_string()),
            data: pmd,
            ttl,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode AddVaultRequest")
    }
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub fn encode_vault_fingerprint_request(
    should_trigger_fingerprint_migration: bool,
    merchant_id: id_type::MerchantId,
    customer_id: id_type::CustomerId,
    pmd: &hyperswitch_domain_models::vault::PaymentMethodVaultingData,
    key: Option<String>,
) -> errors::CustomResult<Vec<u8>, errors::VaultError> {
    if should_trigger_fingerprint_migration {
        let key = key
            .get_required_value("Customer key is required")
            .change_context(errors::VaultError::MissingRequiredField {
                field_name: "Customer key".into(),
            })?;

        let data = serde_json::to_string(&pmd.clone().to_fingerprint_data())
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode Vaulting data to string")?;

        pm_types::VaultFingerprintRequestNew { data, key }
            .encode_to_vec()
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode VaultFingerprintRequestNew")
    } else {
        let data = serde_json::to_string(&pmd)
            .change_context(errors::VaultError::RequestEncodingFailed)
            .attach_printable("Failed to encode Vaulting data to string")?;

        pm_types::VaultFingerprintRequest {
            data,
            key: hyperswitch_domain_models::vault::V1VaultEntityId::new(merchant_id, customer_id),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultFingerprintRequest")
    }
}

#[cfg(feature = "v2")]
#[instrument(skip_all)]
pub fn encode_add_vault_request(
    should_trigger_fingerprint_migration: bool,
    merchant_id: id_type::MerchantId,
    customer_id: &id_type::GlobalCustomerId,
    pmd: hyperswitch_domain_models::vault::PaymentMethodVaultingData,
    ttl: i64,
    vault_id: Option<domain::VaultId>,
) -> errors::CustomResult<Vec<u8>, errors::VaultError> {
    let vault_id = vault_id
        .unwrap_or_else(|| domain::VaultId::generate(common_utils::generate_uuid_v7().to_string()));

    if should_trigger_fingerprint_migration {
        pm_types::AddVaultRequestNew {
            entity_id: merchant_id,
            vault_id,
            data: pmd,
            ttl,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode AddVaultRequestNew")
    } else {
        pm_types::AddVaultRequest {
            entity_id: customer_id.clone(),
            vault_id,
            data: pmd,
            ttl,
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode AddVaultRequest")
    }
}
/// Parse the vault `AddVault` response and extract the `vault_id`.
#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub fn parse_add_vault_response(
    should_trigger_fingerprint_migration: bool,
    resp: String,
) -> errors::CustomResult<domain::VaultId, errors::VaultError> {
    if should_trigger_fingerprint_migration {
        let parsed: pm_types::InternalAddVaultResponseNew = resp
            .parse_struct("InternalAddVaultResponseNew")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse data into InternalAddVaultResponseNew")?;
        Ok(parsed.vault_id)
    } else {
        let parsed: pm_types::InternalAddVaultResponse = resp
            .parse_struct("InternalAddVaultResponse")
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Failed to parse data into InternalAddVaultResponse")?;
        Ok(parsed.vault_id)
    }
}

/// Encode the appropriate `VaultRetrieveRequest` based on the migration flag.
#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub fn encode_vault_retrieve_request(
    should_trigger_fingerprint_migration: bool,
    merchant_id: id_type::MerchantId,
    customer_id: &id_type::CustomerId,
    token_ref: &str,
) -> errors::CustomResult<Vec<u8>, errors::ApiErrorResponse> {
    if should_trigger_fingerprint_migration {
        pm_types::VaultRetrieveRequestNew {
            entity_id: merchant_id,
            vault_id: hyperswitch_domain_models::payment_methods::VaultId::generate(
                token_ref.to_owned(),
            ),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultRetrieveRequest")
        .change_context(errors::ApiErrorResponse::InternalServerError)
    } else {
        pm_types::VaultRetrieveRequest {
            entity_id: hyperswitch_domain_models::vault::V1VaultEntityId::new(
                merchant_id,
                customer_id.to_owned(),
            ),
            vault_id: hyperswitch_domain_models::payment_methods::VaultId::generate(
                token_ref.to_owned(),
            ),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultRetrieveRequest")
        .change_context(errors::ApiErrorResponse::InternalServerError)
    }
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub fn encode_v2_pm_vault_retrieve_request(
    should_trigger_fingerprint_migration: bool,
    merchant_id: id_type::MerchantId,
    customer_id: &id_type::CustomerId,
    vault_id: &domain::VaultId,
) -> errors::CustomResult<Vec<u8>, errors::VaultError> {
    if should_trigger_fingerprint_migration {
        pm_types::VaultRetrieveRequestNew {
            entity_id: merchant_id,
            vault_id: vault_id.clone(),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultRetrieveRequestNew")
    } else {
        pm_types::GenericVaultRetrieveRequest {
            entity_id: customer_id.to_owned(),
            vault_id: vault_id.clone(),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode GenericVaultRetrieveRequest")
    }
}

#[cfg(feature = "v2")]
#[instrument(skip_all)]
pub fn encode_vault_retrieve_request(
    should_trigger_fingerprint_migration: bool,
    merchant_id: id_type::MerchantId,
    customer_id: &id_type::GlobalCustomerId,
    token_ref: &str,
) -> errors::CustomResult<Vec<u8>, errors::ApiErrorResponse> {
    if should_trigger_fingerprint_migration {
        pm_types::VaultRetrieveRequestNew {
            entity_id: merchant_id,
            vault_id: hyperswitch_domain_models::payment_methods::VaultId::generate(
                token_ref.to_owned(),
            ),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultRetrieveRequest")
        .change_context(errors::ApiErrorResponse::InternalServerError)
    } else {
        pm_types::VaultRetrieveRequest {
            entity_id: customer_id.clone(),
            vault_id: hyperswitch_domain_models::payment_methods::VaultId::generate(
                token_ref.to_owned(),
            ),
        }
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultRetrieveRequest")
        .change_context(errors::ApiErrorResponse::InternalServerError)
    }
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn get_client_secret_or_add_payment_method(
    state: &routes::SessionState,
    req: api::PaymentMethodCreate,
    provider: &domain::Provider,
    initiator: Option<&domain::Initiator>,
) -> errors::RouterResponse<api::PaymentMethodResponse> {
    let merchant_id = provider.get_account().get_id();
    let customer_id = req.customer_id.clone().get_required_value("customer_id")?;
    let cards = PmCards { state, provider };
    #[cfg(not(feature = "payouts"))]
    let condition = req.card.is_some();
    #[cfg(feature = "payouts")]
    let condition = req.card.is_some() || req.bank_transfer.is_some() || req.wallet.is_some();
    let key_manager_state = state.into();
    let payment_method_billing_address: Option<Encryptable<Secret<serde_json::Value>>> = req
        .billing
        .clone()
        .async_map(|billing| {
            core_utils::create_encrypted_data(
                &key_manager_state,
                provider.get_key_store(),
                billing,
                type_name!(payment_method::PaymentMethod),
            )
        })
        .await
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to encrypt Payment method billing address")?;

    let connector_mandate_details = req
        .connector_mandate_details
        .clone()
        .map(serde_json::to_value)
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    if condition {
        Box::pin(cards.add_payment_method(&req, initiator)).await
    } else {
        let payment_method_id = generate_id(consts::ID_LENGTH, "pm");

        let res = cards
            .create_payment_method(
                &req,
                &customer_id,
                payment_method_id.as_str(),
                None,
                merchant_id,
                None,
                None,
                None,
                connector_mandate_details,
                Some(enums::PaymentMethodStatus::AwaitingData),
                None,
                payment_method_billing_address,
                None,
                None,
                None,
                None,
                None,
                Default::default(), //Currently this method is used for adding payment method via PaymentMethodCreate API which doesn't support external vault. hence Default i.e. InternalVault is passed for vault type
                None,
                None,
                initiator,
            )
            .await?;

        if res.status == enums::PaymentMethodStatus::AwaitingData {
            add_payment_method_status_update_task(
                &*state.store,
                &res,
                enums::PaymentMethodStatus::AwaitingData,
                enums::PaymentMethodStatus::Inactive,
                merchant_id,
                state.conf.application_source,
                initiator,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "Failed to add payment method status update task in process tracker",
            )?;
        }

        Ok(services::api::ApplicationResponse::Json(
            api::PaymentMethodResponse::foreign_from((None, res)),
        ))
    }
}

#[instrument(skip_all)]
pub fn authenticate_pm_client_secret_and_check_expiry(
    req_client_secret: &String,
    payment_method: &domain::PaymentMethod,
) -> errors::CustomResult<bool, errors::ApiErrorResponse> {
    let stored_client_secret = payment_method
        .client_secret
        .clone()
        .get_required_value("client_secret")
        .change_context(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "client_secret".into(),
        })
        .attach_printable("client secret not found in db")?;

    if req_client_secret != &stored_client_secret {
        Err((errors::ApiErrorResponse::ClientSecretInvalid).into())
    } else {
        let current_timestamp = common_utils::date_time::now();
        let session_expiry = payment_method
            .created_at
            .saturating_add(time::Duration::seconds(consts::DEFAULT_SESSION_EXPIRY));

        let expired = current_timestamp > session_expiry;

        Ok(expired)
    }
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn add_payment_method_data(
    state: routes::SessionState,
    req: api::PaymentMethodCreate,
    provider: domain::Provider,
    initiator: Option<domain::Initiator>,
    pm_id: String,
) -> errors::RouterResponse<api::PaymentMethodResponse> {
    let db = &*state.store;
    let cards = PmCards {
        state: &state,
        provider: &provider,
    };

    let pmd = req
        .payment_method_data
        .clone()
        .get_required_value("payment_method_data")?;
    req.payment_method.get_required_value("payment_method")?;
    let client_secret = req
        .client_secret
        .clone()
        .get_required_value("client_secret")?;
    let payment_method = db
        .find_payment_method(
            provider.get_key_store(),
            pm_id.as_str(),
            provider.get_account().storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
        .attach_printable("Unable to find payment method")?;

    if payment_method.merchant_id != *provider.get_account().get_id() {
        Err(errors::ApiErrorResponse::PaymentMethodNotFound)?
    }

    if payment_method.status != enums::PaymentMethodStatus::AwaitingData {
        return Err((errors::ApiErrorResponse::ClientSecretExpired).into());
    }

    let customer_id = payment_method
        .customer_id
        .clone()
        .get_required_value("customer_id")?;

    let use_merchant_reference_id =
        payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
            &state,
            &provider,
            Some(&customer_id),
        )
        .await;
    let customer = db
        .find_customer_by_customer_id_merchant_id(
            &customer_id,
            provider.get_account().get_id(),
            provider.get_key_store(),
            provider.get_account().storage_scheme,
            use_merchant_reference_id,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)?;

    let client_secret_expired =
        authenticate_pm_client_secret_and_check_expiry(&client_secret, &payment_method)?;

    if client_secret_expired {
        return Err((errors::ApiErrorResponse::ClientSecretExpired).into());
    };
    let key_manager_state = (&state).into();
    match pmd {
        api_models::payment_methods::PaymentMethodCreateData::Card(card) => {
            helpers::validate_card_expiry(&card.card_exp_month, &card.card_exp_year)?;
            let resp = Box::pin(cards.add_card_to_locker(req.clone(), &card, &customer_id, None))
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError);

            match resp {
                Ok((mut domain_pm_resp, duplication_check)) => {
                    if duplication_check.is_some() {
                        let pm_update = storage::PaymentMethodUpdate::StatusUpdate {
                            status: Some(enums::PaymentMethodStatus::Inactive),
                            last_modified_by: initiator
                                .as_ref()
                                .and_then(|initiator| initiator.to_created_by())
                                .map(|last_modified_by| last_modified_by.to_string()),
                        };

                        let compat_action = super::payment_method_modular_forward_compat_action(
                            &state,
                            &payment_method.merchant_id,
                            &provider.get_account().organization_id,
                            payment_method.customer_id.as_ref(),
                        )
                        .await;

                        db.update_payment_method(
                            provider.get_key_store(),
                            payment_method,
                            pm_update,
                            provider.get_account().storage_scheme,
                            compat_action,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to add payment method in db")?;

                        cards
                            .get_or_insert_payment_method(
                                req.clone(),
                                &mut domain_pm_resp,
                                &customer_id,
                                provider.get_key_store(),
                                initiator.as_ref(),
                            )
                            .await?;

                        let pm_resp = api::PaymentMethodResponse::foreign_from(domain_pm_resp);

                        return Ok(services::ApplicationResponse::Json(pm_resp));
                    } else {
                        let locker_id = domain_pm_resp.payment_method_id.clone();
                        domain_pm_resp.payment_method_id.clone_from(&pm_id);
                        domain_pm_resp.client_secret = Some(client_secret.clone());

                        let card_isin = card.card_number.get_card_isin();

                        let card_info = db
                            .get_card_info(card_isin.as_str())
                            .await
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Failed to get card info")?;

                        let updated_card = CardDetailsPaymentMethod {
                            issuer_country: card_info
                                .as_ref()
                                .and_then(|ci| ci.card_issuing_country.clone()),
                            issuer_country_code: card_info
                                .as_ref()
                                .and_then(|code| code.country_code.clone()),
                            last4_digits: Some(card.card_number.get_last4()),
                            expiry_month: Some(card.card_exp_month),
                            expiry_year: Some(card.card_exp_year),
                            nick_name: card.nick_name,
                            card_holder_name: card.card_holder_name,
                            card_network: card_info.as_ref().and_then(|ci| ci.card_network.clone()),
                            card_isin: Some(card_isin),
                            card_issuer: card_info.as_ref().and_then(|ci| ci.card_issuer.clone()),
                            card_type: card_info.as_ref().and_then(|ci| ci.card_type.clone()),
                            card_subtype: card_info
                                .as_ref()
                                .and_then(|ci| ci.card_subtype.clone()),
                            card_segment_type: card_info.as_ref().and_then(|ci| {
                                ci.card_segment_type
                                    .as_deref()
                                    .and_then(|segment_type| segment_type.parse().ok())
                            }),
                            funding_source: card_info.as_ref().and_then(|ci| ci.funding_source),
                            saved_to_locker: true,
                            co_badged_card_data: None,
                        };
                        let pm_data_encrypted: Encryptable<Secret<serde_json::Value>> =
                            core_utils::create_encrypted_data(
                                &key_manager_state,
                                provider.get_key_store(),
                                PaymentMethodsData::Card(updated_card),
                                type_name!(payment_method::PaymentMethod),
                            )
                            .await
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Unable to encrypt payment method data")?;

                         let pm_update = storage::PaymentMethodUpdate::AdditionalDataUpdate {
                             payment_method_data: Some(pm_data_encrypted.into()),
                             status: Some(enums::PaymentMethodStatus::Active),
                             locker_id: Some(locker_id),
                             locker_fingerprint_id: None,
                             network_token_requestor_reference_id: None,
                             payment_method: req.payment_method,
                             payment_method_issuer: req.payment_method_issuer,
                             payment_method_type: req.payment_method_type,
                             network_token_locker_id: None,
                             network_token_payment_method_data: None,
                             last_modified_by: initiator
                                 .as_ref()
                                 .and_then(|initiator| initiator.to_created_by())
                                 .map(|last_modified_by| last_modified_by.to_string()),
                             metadata: None,
                             last_used_at: None,
                             connector_mandate_details: None,
                             network_tokenization_data: None, // setting it to None as write path will be introduced in a later PR
                             connector_payment_method_details: Box::new(None),
                         };

                        let compat_action = super::payment_method_modular_forward_compat_action(
                            &state,
                            &payment_method.merchant_id,
                            &provider.get_account().organization_id,
                            payment_method.customer_id.as_ref(),
                        )
                        .await;

                        db.update_payment_method(
                            provider.get_key_store(),
                            payment_method,
                            pm_update,
                            provider.get_account().storage_scheme,
                            compat_action,
                        )
                        .await
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Failed to add payment method in db")?;

                        if customer.default_payment_method_id.is_none() {
                            let _ = cards
                                .set_default_payment_method(
                                    provider.get_account().get_id(),
                                    &customer_id,
                                    pm_id,
                                    initiator.as_ref(),
                                )
                                .await
                                .map_err(|error| {
                                    logger::error!(
                                        ?error,
                                        "Failed to set the payment method as default"
                                    )
                                });
                        }
                        let pm_resp = api::PaymentMethodResponse::foreign_from(domain_pm_resp);

                        return Ok(services::ApplicationResponse::Json(pm_resp));
                    }
                }
                Err(e) => {
                    let pm_update = storage::PaymentMethodUpdate::StatusUpdate {
                        status: Some(enums::PaymentMethodStatus::Inactive),
                        last_modified_by: initiator
                            .as_ref()
                            .and_then(|initiator| initiator.to_created_by())
                            .map(|last_modified_by| last_modified_by.to_string()),
                    };

                    db.update_payment_method(
                        provider.get_key_store(),
                        payment_method,
                        pm_update,
                        provider.get_account().storage_scheme,
                        // Inactivation is a legacy cleanup write and does not require compat.
                        None,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to update payment method in db")?;

                    return Err(e.attach_printable("Failed to add card to locker"));
                }
            }
        }
        api_models::payment_methods::PaymentMethodCreateData::BankDebit(_)
        | api_models::payment_methods::PaymentMethodCreateData::Wallet(_)
        | api_models::payment_methods::PaymentMethodCreateData::BankRedirect(_)
        => {
            Err(errors::ApiErrorResponse::NotImplemented {
                message: errors::NotImplementedMessage::Reason(
                    "add_payment_method_data not implemented for bank-debit, wallet, or bank-redirect".to_string(),
                ),
            })?
        }
    }
}

#[cfg(feature = "v1")]
#[instrument(skip_all)]
pub async fn update_customer_payment_method(
    state: routes::SessionState,
    provider: domain::Provider,
    initiator: Option<domain::Initiator>,
    req: api::PaymentMethodUpdate,
    payment_method_id: &str,
    pm_data: Option<domain::PaymentMethod>,
) -> errors::RouterResponse<api::CustomerPaymentMethodUpdateResponse> {
    let db = state.store.as_ref();

    let pm = if let Some(pm) = pm_data {
        pm
    } else {
        let payment_method = db
            .find_payment_method(
                provider.get_key_store(),
                payment_method_id,
                provider.get_account().storage_scheme,
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;

        if payment_method.merchant_id != *provider.get_account().get_id() {
            Err(errors::ApiErrorResponse::PaymentMethodNotFound)?
        }
        payment_method
    };

    let customer_id = pm.customer_id.clone().get_required_value("customer_id")?;

    if let Some(cs) = &req.client_secret {
        let is_client_secret_expired = authenticate_pm_client_secret_and_check_expiry(cs, &pm)?;

        utils::when(is_client_secret_expired, || {
            Err(errors::ApiErrorResponse::ClientSecretExpired)
        })
        .attach_printable("Cannot update payment method with an expired client secret")?;
    };

    // Currently update is supported only for cards and wallets
    let (pm, response) = if let Some(card_update) = req.card.clone() {
        utils::when(
            pm.status == enums::PaymentMethodStatus::AwaitingData,
            || {
                Err(errors::ApiErrorResponse::NotSupported {
                    message: "Payment method is awaiting data so it cannot be updated".into(),
                })
            },
        )
        .attach_printable("Cannot update a payment method awaiting data")?;

        utils::when(pm.payment_method_data.is_none(), || {
            Err(errors::ApiErrorResponse::GenericNotFoundError {
                message: "payment_method_data not found".to_string(),
            })
        })
        .attach_printable("Cannot update card details without payment method data")?;

        // Fetch the existing payment method data from db
        let existing_card_data = deserialize_saved_payment_method_data(&pm)?
            .and_then(|pmd| match pmd {
                PaymentMethodsData::Card(crd) => Some(api::CardDetailFromLocker::from(crd)),
                _ => None,
            })
            .ok_or(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to obtain decrypted card object from db")?;

        let is_card_updation_required =
            validate_payment_method_update(card_update.clone(), existing_card_data.clone());

        if is_card_updation_required {
            // Fetch the existing card data from locker for getting card number
            let locker_card_response = Box::pin(get_card_from_locker(
                &state,
                &customer_id,
                &pm.merchant_id,
                pm.locker_id.as_ref().unwrap_or(&pm.payment_method_id),
            ))
            .await
            .attach_printable("Error getting card from locker")?;

            let card_data_from_locker = locker_card_response.get_card();

            if card_update.card_exp_month.is_some() || card_update.card_exp_year.is_some() {
                helpers::validate_card_expiry(
                    card_update
                        .card_exp_month
                        .as_ref()
                        .unwrap_or(&card_data_from_locker.card_exp_month),
                    card_update
                        .card_exp_year
                        .as_ref()
                        .unwrap_or(&card_data_from_locker.card_exp_year),
                )?;
            }

            let updated_card_details = card_update.apply(card_data_from_locker.clone());

            // Construct new payment method object from request
            let new_pm = api::PaymentMethodCreate {
                payment_method: pm.get_payment_method_type(),
                payment_method_type: pm.get_payment_method_subtype(),
                payment_method_issuer: pm.payment_method_issuer.clone(),
                payment_method_issuer_code: pm.payment_method_issuer_code,
                #[cfg(feature = "payouts")]
                bank_transfer: None,
                #[cfg(feature = "payouts")]
                bank_transfer_data: None,
                card: Some(updated_card_details.clone()),
                #[cfg(feature = "payouts")]
                wallet: None,
                metadata: None,
                customer_id: pm.customer_id.clone(),
                client_secret: pm.client_secret.clone(),
                payment_method_data: None,
                card_network: None,
                billing: None,
                connector_mandate_details: None,
                network_transaction_id: None,
            };
            new_pm.validate()?;
            let cards = PmCards {
                state: &state,
                provider: &provider,
            };
            // Delete old payment method from locker
            cards
                .delete_card_from_locker(
                    &customer_id,
                    &pm.merchant_id,
                    pm.locker_id.as_ref().unwrap_or(&pm.payment_method_id),
                )
                .await?;

            // Add the updated payment method data to locker
            let (add_card_resp, _) = Box::pin(cards.add_card_to_locker(
                new_pm.clone(),
                &updated_card_details,
                &customer_id,
                Some(pm.locker_id.as_ref().unwrap_or(&pm.payment_method_id)),
            ))
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to add updated payment method to locker")?;

            // Construct new updated card object. Consider a field if passed in request or else populate it with the existing value from existing_card_data
            let updated_card = Some(api::CardDetailFromLocker {
                scheme: existing_card_data.scheme,
                last4_digits: card_update
                    .last4_digits
                    .or(Some(card_data_from_locker.card_number.get_last4())),
                issuer_country: card_update
                    .issuer_country
                    .or(existing_card_data.issuer_country),
                issuer_country_code: card_update
                    .issuer_country_code
                    .or(existing_card_data.issuer_country_code),
                card_number: existing_card_data.card_number,
                expiry_month: card_update
                    .card_exp_month
                    .or(existing_card_data.expiry_month),
                expiry_year: card_update.card_exp_year.or(existing_card_data.expiry_year),
                card_token: existing_card_data.card_token,
                card_fingerprint: existing_card_data.card_fingerprint,
                card_holder_name: card_update
                    .card_holder_name
                    .or(existing_card_data.card_holder_name),
                nick_name: card_update.nick_name.or(existing_card_data.nick_name),
                card_network: card_update.card_network.or(existing_card_data.card_network),
                card_isin: existing_card_data.card_isin,
                card_issuer: card_update.card_issuer.or(existing_card_data.card_issuer),
                card_type: existing_card_data.card_type,
                card_subtype: existing_card_data.card_subtype,
                card_segment_type: existing_card_data.card_segment_type,
                funding_source: existing_card_data.funding_source,
                saved_to_locker: true,
            });

            let updated_pmd = updated_card.as_ref().map(|card| {
                PaymentMethodsData::Card(CardDetailsPaymentMethod::from((card.clone(), None)))
            });
            let key_manager_state = (&state).into();
            let pm_data_encrypted: Option<Encryptable<Secret<serde_json::Value>>> = updated_pmd
                .async_map(|updated_pmd| {
                    core_utils::create_encrypted_data(
                        &key_manager_state,
                        provider.get_key_store(),
                        updated_pmd,
                        type_name!(payment_method::PaymentMethod),
                    )
                })
                .await
                .transpose()
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt payment method data")?;

            let pm_update = storage::PaymentMethodUpdate::PaymentMethodDataUpdate {
                payment_method_data: pm_data_encrypted.map(Into::into),
                last_modified_by: initiator
                    .as_ref()
                    .and_then(|initiator| initiator.to_created_by())
                    .map(|last_modified_by| last_modified_by.to_string()),
            };

            let compat_action = super::payment_method_modular_forward_compat_action(
                &state,
                &pm.merchant_id,
                &provider.get_account().organization_id,
                pm.customer_id.as_ref(),
            )
            .await;

            let pm = db
                .update_payment_method(
                    provider.get_key_store(),
                    pm.clone(),
                    pm_update,
                    provider.get_account().storage_scheme,
                    compat_action,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to update payment method in db")?;

            let response = api::CustomerPaymentMethodUpdateResponse {
                merchant_id: add_card_resp.merchant_id,
                customer_id: add_card_resp.customer_id,
                payment_method_id: pm.payment_method_id.clone(),
                payment_method: add_card_resp.payment_method,
                payment_method_type: add_card_resp.payment_method_type,
                #[cfg(feature = "payouts")]
                bank_transfer: add_card_resp.bank_transfer,
                card: add_card_resp.card,
                wallet: None,
                metadata: pm.get_payment_method_metadata(locker_card_response.get_metadata()),
                created: add_card_resp.created,
                recurring_enabled: add_card_resp.recurring_enabled,
                installment_payment_enabled: add_card_resp.installment_payment_enabled,
                payment_experience: add_card_resp.payment_experience,
                last_used_at: Some(pm.last_used_at),
                client_secret: add_card_resp.client_secret,
            };
            Ok((pm, response))
        } else {
            // Return existing payment method data as response without any changes
            // since locker is not called, no metadata is merged to payment method metadata
            let response =
                customer_payment_method_update_response(&pm, Some(existing_card_data), None);
            Ok((pm, response))
        }
    } else if let Some(wallet_update) = req.wallet.clone() {
        utils::when(
            pm.payment_method != Some(common_enums::PaymentMethod::Wallet),
            || {
                Err(errors::ApiErrorResponse::InvalidRequestData {
                    message: "The Payment Method is not wallet".to_string(),
                })
            },
        )
        .attach_printable("Cannot update wallet details for a non-wallet payment method")?;

        let updated_pmd = PaymentMethodsData::WalletDetails(wallet_update);
        let key_manager_state = (&state).into();
        let pm_data_encrypted = core_utils::create_encrypted_data(
            &key_manager_state,
            provider.get_key_store(),
            updated_pmd,
            type_name!(payment_method::PaymentMethod),
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to encrypt payment method data")?;

        let pm_update = storage::PaymentMethodUpdate::PaymentMethodDataUpdate {
            payment_method_data: Some(pm_data_encrypted.into()),
            last_modified_by: initiator
                .as_ref()
                .and_then(|initiator| initiator.to_created_by())
                .map(|last_modified_by| last_modified_by.to_string()),
        };

        let compat_action = super::payment_method_modular_forward_compat_action(
            &state,
            &pm.merchant_id,
            &provider.get_account().organization_id,
            pm.customer_id.as_ref(),
        )
        .await;

        let pm = db
            .update_payment_method(
                provider.get_key_store(),
                pm.clone(),
                pm_update,
                provider.get_account().storage_scheme,
                compat_action,
            )
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to update payment method in db")?;

        let response = customer_payment_method_update_response(&pm, None, req.wallet.clone());
        Ok((pm, response))
    } else if req.update_last_used_at.is_some() {
        let payment_method_data = deserialize_saved_payment_method_data(&pm)?;
        let (card, wallet) = match payment_method_data {
            Some(PaymentMethodsData::Card(card)) => {
                (Some(api::CardDetailFromLocker::from(card)), None)
            }
            Some(PaymentMethodsData::WalletDetails(wallet)) => (None, Some(wallet)),
            _ => (None, None),
        };
        let response = customer_payment_method_update_response(&pm, card, wallet);
        Ok((pm, response))
    } else {
        Err(report!(errors::ApiErrorResponse::NotSupported {
            message: "Payment method update for the given payment method is not supported".into()
        }))
        .attach_printable("No supported payment method update was provided")
    }?;

    let response = if req.update_last_used_at == Some(true) {
        let updated_payment_method = update_last_used_at(
            &pm,
            &state,
            provider.get_account().storage_scheme,
            provider.get_key_store(),
        )
        .await
        .attach_printable("Failed to update saved payment method last_used_at")?;
        api::CustomerPaymentMethodUpdateResponse {
            last_used_at: Some(updated_payment_method.last_used_at),
            ..response
        }
    } else {
        response
    };

    Ok(services::ApplicationResponse::Json(response))
}

#[cfg(feature = "v1")]
fn deserialize_saved_payment_method_data(
    pm: &domain::PaymentMethod,
) -> errors::RouterResult<Option<PaymentMethodsData>> {
    pm.payment_method_data
        .as_ref()
        .map(|data| {
            data.get_inner()
                .clone()
                .expose()
                .parse_value::<PaymentMethodsData>("PaymentMethodsData")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Failed to deserialize saved payment method data")
        })
        .transpose()
}

#[cfg(feature = "v1")]
fn customer_payment_method_update_response(
    pm: &domain::PaymentMethod,
    card: Option<api::CardDetailFromLocker>,
    wallet: Option<PaymentMethodDataWalletInfo>,
) -> api::CustomerPaymentMethodUpdateResponse {
    api::CustomerPaymentMethodUpdateResponse {
        merchant_id: pm.merchant_id.clone(),
        customer_id: pm.customer_id.clone(),
        payment_method_id: pm.payment_method_id.clone(),
        payment_method: pm.get_payment_method_type(),
        payment_method_type: pm.get_payment_method_subtype(),
        #[cfg(feature = "payouts")]
        bank_transfer: None,
        card,
        wallet,
        metadata: pm.get_payment_method_metadata(None),
        created: Some(pm.created_at),
        recurring_enabled: Some(false),
        installment_payment_enabled: Some(false),
        payment_experience: Some(vec![api_models::enums::PaymentExperience::RedirectToUrl]),
        last_used_at: Some(pm.last_used_at),
        client_secret: pm.client_secret.clone(),
    }
}

#[cfg(feature = "v1")]
pub(crate) fn get_paypal_wallet_info(
    connector_response: Option<&hyperswitch_domain_models::router_data::ConnectorResponseData>,
) -> Option<PaymentMethodDataWalletInfo> {
    match connector_response?.additional_payment_method_data.as_ref()? {
        hyperswitch_domain_models::router_data::AdditionalPaymentMethodConnectorResponse::Paypal {
            email,
            payer_id,
        } if email.is_some() || payer_id.is_some() => Some(PaymentMethodDataWalletInfo {
            last4: None,
            device_pan_bin: None,
            device_pan_extended_bin: None,
            device_pan_exp_month: None,
            device_pan_exp_year: None,
            card_network: None,
            card_type: None,
            card_exp_month: None,
            card_exp_year: None,
            auth_code: None,
            email: email.clone(),
            provider_details: Some(WalletProviderDetails::PayPal(PaypalWalletInfo {
                payer_id: payer_id.clone(),
            })),
        }),
        _ => None,
    }
}

/// Prepares merged PayPal wallet data without fetching or updating the PM.
#[cfg(feature = "v1")]
pub async fn prepare_saved_wallet_data_from_connector_response(
    state: &routes::SessionState,
    platform: &domain::Platform,
    pm: &domain::PaymentMethod,
    connector_disclosed_details: &domain::PaypalRedirection,
) -> errors::RouterResult<Option<Encryption>> {
    match pm.get_payment_method_subtype() {
        Some(enums::PaymentMethodType::Paypal) => {
            match (
                connector_disclosed_details.email.as_ref(),
                connector_disclosed_details.payer_id.as_ref(),
            ) {
                (None, None) => Ok(None),
                (email, payer_id) => {
                    let mut wallet_info = PaymentMethodDataWalletInfo {
                        last4: None,
                        device_pan_bin: None,
                        device_pan_extended_bin: None,
                        device_pan_exp_month: None,
                        device_pan_exp_year: None,
                        card_network: None,
                        card_type: None,
                        card_exp_month: None,
                        card_exp_year: None,
                        auth_code: None,
                        email: email.cloned(),
                        provider_details: Some(WalletProviderDetails::PayPal(PaypalWalletInfo {
                            payer_id: payer_id.cloned(),
                        })),
                    };
                    let saved_data = pm
                        .payment_method_data
                        .as_ref()
                        .map(|data| {
                            data.get_inner()
                                .peek()
                                .clone()
                                .parse_value::<domain::PaymentMethodsData>("PaymentMethodsData")
                        })
                        .transpose()
                        .change_context(errors::ApiErrorResponse::InternalServerError)
                        .attach_printable("Unable to parse saved PayPal wallet data")?;

                    if let Some(domain::PaymentMethodsData::WalletDetails(mut saved_wallet)) =
                        saved_data
                    {
                        saved_wallet.email = wallet_info.email.or(saved_wallet.email);
                        saved_wallet.provider_details = WalletProviderDetails::merge(
                            wallet_info.provider_details,
                            saved_wallet.provider_details,
                        );
                        wallet_info = saved_wallet;
                    }

                    let encrypted_data = core_utils::create_encrypted_data(
                        &state.into(),
                        platform.get_provider().get_key_store(),
                        domain::PaymentMethodsData::WalletDetails(wallet_info),
                        type_name!(payment_method::PaymentMethod),
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Unable to encrypt PayPal wallet data")?;

                    Ok(Some(encrypted_data.into()))
                }
            }
        }
        Some(..) | None => Ok(None),
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn prepare_payment_method_update_from_connector_details(
    state: &routes::SessionState,
    platform: &domain::Platform,
    pm: &domain::PaymentMethod,
    merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    connector_disclosed_details: &domain::PaymentMethodData,
    business_profile: &Profile,
) -> errors::RouterResult<storage::PaymentMethodUpdate> {
    match connector_disclosed_details {
        domain::PaymentMethodData::BankRedirect(bank_redirect_update) => {
            Box::pin(prepare_bank_redirect_payment_method_update(
                state,
                platform,
                pm,
                merchant_connector_id,
                bank_redirect_update.clone(),
                business_profile,
            ))
            .await
        }
        domain::PaymentMethodData::Wallet(domain::WalletData::PaypalRedirect(details)) => {
            let payment_method_data =
                prepare_saved_wallet_data_from_connector_response(state, platform, pm, details)
                    .await?;

            Ok(storage::PaymentMethodUpdate::AdditionalDataUpdate {
                payment_method_data,
                last_used_at: Some(common_utils::date_time::now()),
                last_modified_by: platform
                    .get_initiator()
                    .and_then(|initiator| initiator.to_created_by())
                    .map(|initiator| initiator.to_string()),
                status: None,
                locker_id: None,
                locker_fingerprint_id: None,
                payment_method: None,
                payment_method_type: None,
                payment_method_issuer: None,
                network_token_requestor_reference_id: None,
                network_token_locker_id: None,
                network_token_payment_method_data: None,
                metadata: None,
                connector_mandate_details: None,
                network_tokenization_data: None,
                connector_payment_method_details: Box::new(None),
            })
        }
        _ => Err(report!(errors::ApiErrorResponse::NotImplemented {
            message: errors::NotImplementedMessage::Reason(
                "Payment method update from connector disclosed details".to_string(),
            )
        })),
    }
}

#[cfg(feature = "v1")]
pub async fn get_vault_fingerprint(
    state: &routes::SessionState,
    merchant_id: &id_type::MerchantId,
    customer_id: &id_type::CustomerId,
    pmd: &hyperswitch_domain_models::vault::PaymentMethodVaultingData,
) -> errors::CustomResult<String, errors::VaultError> {
    let data = serde_json::to_string(pmd)
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode vaulting data to string")?;

    let payload = pm_types::VaultFingerprintRequest {
        key: hyperswitch_domain_models::vault::V1VaultEntityId::new(
            merchant_id.clone(),
            customer_id.clone(),
        ),
        data,
    }
    .encode_to_vec()
    .change_context(errors::VaultError::RequestEncodingFailed)
    .attach_printable("Failed to encode VaultFingerprintRequest")?;

    let resp = vault::call_to_vault::<pm_types::GetVaultFingerprint>(state, payload, None, None)
        .await
        .change_context(errors::VaultError::VaultAPIError)
        .attach_printable("Call to vault failed")?;

    let fingerprint_resp: pm_types::VaultFingerprintResponse = resp
        .parse_struct("VaultFingerprintResponse")
        .change_context(errors::VaultError::ResponseDeserializationFailed)
        .attach_printable("Failed to parse data into VaultFingerprintResponse")?;

    Ok(fingerprint_resp.fingerprint_id)
}

/// Prepares a payment method update with bank redirect details after vaulting the
/// bank redirect data in the locker.
#[cfg(feature = "v1")]
pub async fn prepare_bank_redirect_payment_method_update(
    state: &routes::SessionState,
    platform: &domain::Platform,
    pm: &domain::PaymentMethod,
    merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,
    bank_redirect_update: hyperswitch_domain_models::payment_method_data::BankRedirectData,
    business_profile: &Profile,
) -> errors::CustomResult<storage::PaymentMethodUpdate, errors::ApiErrorResponse> {
    let key_manager_state = state.into();
    let provider = platform.get_provider();
    let initiator = platform.get_initiator().cloned();

    let payment_method_data = domain::PaymentMethodData::BankRedirect(bank_redirect_update.clone());

    match bank_redirect_update {
        hyperswitch_domain_models::payment_method_data::BankRedirectData::OpenBanking {
            account_number,
            iban,
            sort_code,
            account_holder_name,
            additional_details,
            bank_name,
        } => {
            // Use the standardized helper function to build PaymentMethodCreate request
            let pm_create_req = get_payment_method_create_request(
                Some(&payment_method_data),
                pm.payment_method,
                pm.payment_method_type,
                &pm.customer_id,
                None,
                None,
            )
            .await?;

            // Vault the bank redirect data using save_in_locker (supports external vault routing)
            let (vault_resp, _dup_check) = Box::pin(tokenization::save_in_locker(
                state,
                platform,
                pm_create_req,
                None, // card_detail not needed for bank redirect
                business_profile,
                common_enums::WalletDecryptedToken::None,
            ))
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to vault bank redirect data")?;

            let locker_id = vault_resp.payment_method_id.clone();
            let locker_fingerprint_id = vault_resp.locker_fingerprint_id.clone();

            let masked_iban =
                iban.map(|iban| common_utils::new_type::mask_sensitive_field(iban.peek(), 4));
            let masked_account_number = account_number.map(|account_number| {
                common_utils::new_type::mask_sensitive_field(account_number.peek(), 4)
            });
            let masked_sort_code = sort_code
                .map(|sort_code| common_utils::new_type::mask_sensitive_field(sort_code.peek(), 4));

            let updated_pmd = domain::PaymentMethodsData::BankRedirect(
                domain::BankRedirectDetailsPaymentMethod::OpenBanking {
                    masked_account_number,
                    masked_iban,
                    masked_sort_code,
                    account_holder_name,
                    bank_name,
                },
            );

            let pm_data_encrypted: crypto::OptionalEncryptableValue = Some(
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    provider.get_key_store(),
                    updated_pmd,
                    type_name!(payment_method::PaymentMethod),
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt bank redirect payment method data")?,
            );

            let connector_payment_method_details = merchant_connector_id
                .zip(additional_details)
                .map(|(mca_id, details)| {
                    Secret::new(serde_json::json!({
                        mca_id.get_string_repr(): details.expose()
                    }))
                });

            Ok(storage::PaymentMethodUpdate::AdditionalDataUpdate {
                payment_method_data: pm_data_encrypted.map(Into::into),
                locker_id: Some(locker_id),
                locker_fingerprint_id,
                status: Some(common_enums::PaymentMethodStatus::Active),
                payment_method: pm.payment_method,
                payment_method_type: pm.payment_method_type,
                payment_method_issuer: pm.payment_method_issuer.clone(),
                network_token_requestor_reference_id: None,
                network_token_locker_id: None,
                network_token_payment_method_data: None,
                last_modified_by: initiator
                    .and_then(|initiator| initiator.to_created_by())
                    .map(|last_modified_by| last_modified_by.to_string()),
                metadata: None,
                last_used_at: Some(common_utils::date_time::now()),
                connector_mandate_details: None,
                network_tokenization_data: None,
                connector_payment_method_details: Box::new(connector_payment_method_details),
            })
        }
        hyperswitch_domain_models::payment_method_data::BankRedirectData::Trustly {
            country: _,
            account_holder_name,
            bank_name,
            additional_details,
            bank_last_digits,
            connector_instrument_id,
        } => {
            let locker_fingerprint_id = match (pm.customer_id.as_ref(), connector_instrument_id) {
                (Some(customer_id), Some(connector_instrument_id)) => Some(
                    get_vault_fingerprint(
                        state,
                        &pm.merchant_id,
                        customer_id,
                        &hyperswitch_domain_models::vault::PaymentMethodVaultingData::BankRedirect(
                            hyperswitch_domain_models::payment_method_data::BankRedirectDetail::Trustly {
                                connector_instrument_id,
                            },
                        ),
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to derive the Trustly account fingerprint")?,
                ),
                _ => None,
            };

            let updated_pmd = domain::PaymentMethodsData::BankRedirect(
                domain::BankRedirectDetailsPaymentMethod::Trustly {
                    bank_last_digits: bank_last_digits.map(|digits| digits.peek().to_owned()),
                    account_holder_name,
                    bank_name,
                },
            );

            let pm_data_encrypted: crypto::OptionalEncryptableValue = Some(
                core_utils::create_encrypted_data(
                    &key_manager_state,
                    provider.get_key_store(),
                    updated_pmd,
                    type_name!(payment_method::PaymentMethod),
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Unable to encrypt bank redirect payment method data")?,
            );

            let connector_payment_method_details = merchant_connector_id
                .zip(additional_details)
                .map(|(mca_id, details)| {
                    Secret::new(serde_json::json!({
                        mca_id.get_string_repr(): details.expose()
                    }))
                });

            Ok(storage::PaymentMethodUpdate::AdditionalDataUpdate {
                payment_method_data: pm_data_encrypted.map(Into::into),
                // Nothing was vaulted, so there is no locker entry to point at.
                locker_id: None,
                locker_fingerprint_id,
                status: Some(common_enums::PaymentMethodStatus::Active),
                payment_method: pm.payment_method,
                payment_method_type: pm.payment_method_type,
                payment_method_issuer: pm.payment_method_issuer.clone(),
                network_token_requestor_reference_id: None,
                network_token_locker_id: None,
                network_token_payment_method_data: None,
                last_modified_by: initiator
                    .and_then(|initiator| initiator.to_created_by())
                    .map(|last_modified_by| last_modified_by.to_string()),
                metadata: None,
                last_used_at: Some(common_utils::date_time::now()),
                connector_mandate_details: None,
                network_tokenization_data: None,
                connector_payment_method_details: Box::new(connector_payment_method_details),
            })
        }
        _ => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
            message: "Payment method type does not carry saveable bank redirect details"
                .to_string(),
        })),
    }
}

#[cfg(feature = "v1")]
pub fn validate_payment_method_update(
    card_updation_obj: CardDetailUpdate,
    existing_card_data: api::CardDetailFromLocker,
) -> bool {
    // Return true If any one of the below condition returns true,
    // If a field is not passed in the update request, return false.
    // If the field is present, it depends on the existing field data:
    // - If existing field data is not present, or if it is present and doesn't match
    //   the update request data, then return true.
    // - Or else return false
    card_updation_obj
        .card_exp_month
        .map(|exp_month| exp_month.expose())
        .is_some_and(|new_exp_month| {
            existing_card_data
                .expiry_month
                .map(|exp_month| exp_month.expose())
                != Some(new_exp_month)
        })
        || card_updation_obj
            .card_exp_year
            .map(|exp_year| exp_year.expose())
            .is_some_and(|new_exp_year| {
                existing_card_data
                    .expiry_year
                    .map(|exp_year| exp_year.expose())
                    != Some(new_exp_year)
            })
        || card_updation_obj
            .card_holder_name
            .map(|name| name.expose())
            .is_some_and(|new_card_holder_name| {
                existing_card_data
                    .card_holder_name
                    .map(|name| name.expose())
                    != Some(new_card_holder_name)
            })
        || card_updation_obj
            .nick_name
            .map(|nick_name| nick_name.expose())
            .is_some_and(|new_nick_name| {
                existing_card_data
                    .nick_name
                    .map(|nick_name| nick_name.expose())
                    != Some(new_nick_name)
            })
}

#[cfg(feature = "v2")]
pub fn validate_payment_method_update(
    _card_updation_obj: CardDetailUpdate,
    _existing_card_data: api::CardDetailFromLocker,
) -> bool {
    todo!()
}

// Wrapper function to switch lockers

pub async fn get_card_from_locker(
    state: &routes::SessionState,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    card_reference: &str,
) -> errors::RouterResult<LockerCardResponse> {
    metrics::GET_FROM_LOCKER.add(1, &[]);

    let get_card_from_rs_locker_resp =
        Box::pin(common_utils::metrics::utils::record_operation_time(
            async {
                get_card_from_vault(state, customer_id, merchant_id, card_reference)
                    .await
                    .map_err(|err| match err.current_context() {
                        errors::VaultError::FetchCardFailed => {
                            err.change_context(errors::ApiErrorResponse::GenericNotFoundError {
                                message: "Card not found in vault".to_string(),
                            })
                        }
                        _ => err
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Error getting card from card vault"),
                    })
                    .inspect_err(|_| {
                        metrics::CARD_LOCKER_FAILURES.add(
                            1,
                            router_env::metric_attributes!(
                                ("locker", "rust"),
                                ("operation", "get")
                            ),
                        );
                    })
            },
            &metrics::CARD_GET_TIME,
            router_env::metric_attributes!(("locker", "rust")),
        ))
        .await?;

    logger::debug!("card retrieved from rust locker");
    Ok(get_card_from_rs_locker_resp)
}

#[cfg(feature = "v2")]
pub async fn delete_card_by_locker_id(
    state: &routes::SessionState,
    id: &id_type::GlobalCustomerId,
    merchant_id: &id_type::MerchantId,
) -> errors::RouterResult<payment_methods::DeleteCardResp> {
    todo!()
}

#[instrument(skip_all)]
pub async fn decode_and_decrypt_locker_data(
    state: &routes::SessionState,
    key_store: &domain::MerchantKeyStore,
    enc_card_data: String,
) -> errors::CustomResult<Secret<String>, errors::VaultError> {
    let key = key_store.key.get_inner().peek();
    let decoded_bytes = hex::decode(&enc_card_data)
        .change_context(errors::VaultError::ResponseDeserializationFailed)
        .attach_printable("Failed to decode hex string into bytes")?;
    // Decrypt
    common_utils::metrics::utils::record_operation_time(
        domain::types::crypto_operation(
            &state.into(),
            type_name!(payment_method::PaymentMethod),
            domain::types::CryptoOperation::DecryptOptional(Some(Encryption::new(
                decoded_bytes.into(),
            ))),
            Identifier::Merchant(key_store.merchant_id.clone()),
            key,
        ),
        &metrics::PAYMENT_METHOD_CRYPTO_DURATION,
        router_env::metric_attributes!(("operation", "decrypt")),
    )
    .await
    .and_then(|val| val.try_into_optionaloperation())
    .change_context(errors::VaultError::FetchPaymentMethodFailed)?
    .map_or(
        Err(report!(errors::VaultError::FetchPaymentMethodFailed)),
        |d| Ok(d.into_inner()),
    )
}

#[instrument(skip_all)]
pub async fn get_encrypted_data_from_vault<'a>(
    state: &'a routes::SessionState,
    key_store: &domain::MerchantKeyStore,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    payment_method_reference: &'a str,
) -> errors::CustomResult<Secret<String>, errors::VaultError> {
    let locker = &state.conf.locker;
    let jwekey = state.conf.jwekey.get_inner();

    let payment_method_data = if !locker.mock_locker {
        let payload = payment_methods::CardReqBody {
            merchant_id: merchant_id.to_owned(),
            merchant_customer_id: customer_id.to_owned(),
            card_reference: payment_method_reference.to_string(),
        };

        let get_card_resp: payment_methods::RetrieveCardResp = payment_methods::call_vault_api(
            state,
            jwekey,
            locker,
            &payload,
            router_consts::LOCKER_RETRIEVE_CARD_PATH,
            state.tenant.tenant_id.clone(),
            state.request_id.clone(),
        )
        .await
        .change_context(errors::VaultError::FetchPaymentMethodFailed)
        .attach_printable("Making get payment method request failed")?;

        let retrieve_card_resp = get_card_resp
            .payload
            .get_required_value("RetrieveCardRespPayload")
            .change_context(errors::VaultError::FetchPaymentMethodFailed)
            .attach_printable("Failed to retrieve field - payload from RetrieveCardResp")?;
        let enc_card_data = retrieve_card_resp
            .enc_card_data
            .get_required_value("enc_card_data")
            .change_context(errors::VaultError::FetchPaymentMethodFailed)
            .attach_printable(
                "Failed to retrieve field - enc_card_data from RetrieveCardRespPayload",
            )?;
        decode_and_decrypt_locker_data(state, key_store, enc_card_data.peek().to_string()).await?
    } else {
        mock_get_payment_method(state, key_store, payment_method_reference)
            .await?
            .payment_method
            .payment_method_data
    };
    Ok(payment_method_data)
}

#[instrument(skip_all)]
pub async fn add_card_to_vault(
    state: &routes::SessionState,
    payload: &payment_methods::StoreLockerReq,
    customer_id: &id_type::CustomerId,
) -> errors::CustomResult<payment_methods::StoreCardRespPayload, errors::VaultError> {
    let locker = &state.conf.locker;
    let jwekey = state.conf.jwekey.get_inner();
    let db = &*state.store;
    let stored_card_response = if !locker.mock_locker {
        payment_methods::call_vault_api(
            state,
            jwekey,
            locker,
            payload,
            router_consts::LOCKER_ADD_CARD_PATH,
            state.tenant.tenant_id.clone(),
            state.request_id.clone(),
        )
        .await
        .change_context(errors::VaultError::SaveCardFailed)?
    } else {
        let card_id = generate_id(consts::ID_LENGTH, "card");
        mock_call_to_locker_hs(db, &card_id, payload, None, None, Some(customer_id)).await?
    };

    let stored_card = stored_card_response
        .payload
        .get_required_value("StoreCardRespPayload")
        .change_context(errors::VaultError::SaveCardFailed)?;
    Ok(stored_card)
}

#[instrument(skip_all)]
pub async fn call_vault_service<T>(
    state: &routes::SessionState,
    request: Request,
    flow_name: &str,
) -> errors::CustomResult<T, errors::VaultError>
where
    T: serde::de::DeserializeOwned,
{
    let locker = &state.conf.locker;
    let jwekey = state.conf.jwekey.get_inner();
    let response_type_name = type_name!(T);

    let start = std::time::Instant::now();
    let response_result = services::call_connector_api(state, request, flow_name, None).await;
    if let Some(context) = state.payment_metrics_context {
        let operation = match flow_name {
            router_consts::LOCKER_ADD_CARD_PATH => "store",
            router_consts::LOCKER_RETRIEVE_CARD_PATH => "retrieve",
            router_consts::LOCKER_DELETE_CARD_PATH => "delete",
            _ => "other",
        };
        let succeeded = response_result
            .as_ref()
            .is_ok_and(|response| response.is_ok());
        metrics::record_vault_call(start.elapsed(), operation, succeeded, context);
    }
    let response = response_result.change_context(errors::VaultError::ApiError)?;

    let is_locker_call_succeeded = response.is_ok();

    let jwe_body = response
        .unwrap_or_else(|err| err)
        .response
        .parse_struct::<services::JweBody>("JweBody")
        .change_context(errors::VaultError::ResponseDeserializationFailed)
        .attach_printable("Failed while parsing locker response into JweBody")?;

    let decrypted_payload = payment_methods::get_decrypted_response_payload(
        jwekey,
        jwe_body,
        locker.decryption_scheme.clone(),
    )
    .await
    .change_context(errors::VaultError::ResponseDeserializationFailed)
    .attach_printable("Failed while decrypting locker payload response")?;

    // Irrespective of locker's response status, payload is JWE + JWS decrypted. But based on locker's status,
    // if Ok, deserialize the decrypted payload into given type T
    // if Err, raise an error including locker error message too
    if is_locker_call_succeeded {
        let stored_card_resp: Result<T, error_stack::Report<errors::VaultError>> =
            decrypted_payload
                .parse_struct(response_type_name)
                .change_context(errors::VaultError::ResponseDeserializationFailed)
                .attach_printable_lazy(|| {
                    format!("Failed while parsing locker response into {response_type_name}")
                });
        stored_card_resp
    } else {
        Err::<T, error_stack::Report<errors::VaultError>>((errors::VaultError::ApiError).into())
            .attach_printable_lazy(|| format!("Locker error response: {decrypted_payload:?}"))
    }
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn update_payment_method_metadata_and_network_token_data_and_last_used(
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    pm_metadata: Option<serde_json::Value>,
    network_token_requestor_reference_id: Option<String>,
    network_token_locker_id: Option<String>,
    pm_network_token_data_encrypted: Option<Encryptable<Secret<serde_json::Value>>>,
    storage_scheme: MerchantStorageScheme,
    initiator: Option<&domain::Initiator>,
    compat_action: Option<domain::PaymentMethodCompatAction>,
) -> errors::CustomResult<(), errors::VaultError> {
    let pm_update = payment_method::PaymentMethodUpdate::AdditionalDataUpdate {
        locker_id: None,
        locker_fingerprint_id: None,
        payment_method_data: None,
        status: None,
        payment_method: None,
        payment_method_type: None,
        payment_method_issuer: None,
        network_token_requestor_reference_id,
        network_token_locker_id,
        network_token_payment_method_data: pm_network_token_data_encrypted.map(Into::into),
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
        metadata: pm_metadata,
        last_used_at: Some(common_utils::date_time::now()),
        connector_mandate_details: None,
        network_tokenization_data: None, // setting this to None as write path will be introduced in a later PR
        connector_payment_method_details: Box::new(None),
    };

    db.update_payment_method(key_store, pm, pm_update, storage_scheme, compat_action)
        .await
        .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn update_payment_method_network_token_data(
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    network_token_requestor_reference_id: Option<String>,
    network_token_locker_id: Option<String>,
    pm_network_token_data_encrypted: Option<Encryptable<Secret<serde_json::Value>>>,
    storage_scheme: MerchantStorageScheme,
    initiator: Option<&domain::Initiator>,
    compat_action: Option<domain::PaymentMethodCompatAction>,
) -> errors::CustomResult<(), errors::VaultError> {
    let pm_update = payment_method::PaymentMethodUpdate::NetworkTokenDataUpdate {
        network_token_requestor_reference_id,
        network_token_locker_id,
        network_token_payment_method_data: pm_network_token_data_encrypted.map(Into::into),
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
        network_tokenization_data: None, // setting this to None as write path will be introduced in a later PR
    };

    db.update_payment_method(key_store, pm, pm_update, storage_scheme, compat_action)
        .await
        .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn update_payment_method_and_last_used(
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    payment_method_update: Option<Encryption>,
    storage_scheme: MerchantStorageScheme,
    card_scheme: Option<String>,
    initiator: Option<&domain::Initiator>,
    compat_action: Option<domain::PaymentMethodCompatAction>,
) -> errors::CustomResult<(), errors::VaultError> {
    let pm_update = payment_method::PaymentMethodUpdate::UpdatePaymentMethodDataAndLastUsed {
        payment_method_data: payment_method_update,
        scheme: card_scheme,
        last_used_at: common_utils::date_time::now(),
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
    };
    db.update_payment_method(key_store, pm, pm_update, storage_scheme, compat_action)
        .await
        .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn update_payment_method_connector_mandate_details(
    state: &routes::SessionState,
    organization_id: &id_type::OrganizationId,
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    connector_mandate_details: Option<CommonMandateReference>,
    storage_scheme: MerchantStorageScheme,
    initiator: Option<&domain::Initiator>,
) -> errors::CustomResult<(), errors::VaultError> {
    let pm_update = payment_method::PaymentMethodUpdate::ConnectorMandateDetailsUpdate {
        connector_mandate_details: connector_mandate_details.map(|cmd| cmd.into()),
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
    };

    db.update_payment_method(
        key_store,
        pm,
        pm_update,
        storage_scheme,
        Some(super::payment_method_modular_backward_compat_action(
            state,
            organization_id,
        )),
    )
    .await
    .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[cfg(feature = "v1")]
pub async fn update_payment_method_connector_mandate_details(
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    connector_mandate_details: Option<CommonMandateReference>,
    storage_scheme: MerchantStorageScheme,
    initiator: Option<&domain::Initiator>,
    compat_action: Option<domain::PaymentMethodCompatAction>,
) -> errors::CustomResult<(), errors::VaultError> {
    let connector_mandate_details_value = connector_mandate_details
        .map(|common_mandate| {
            common_mandate.get_mandate_details_value().map_err(|err| {
                router_env::logger::error!("Failed to get get_mandate_details_value : {:?}", err);
                errors::VaultError::UpdateInPaymentMethodTableFailed
            })
        })
        .transpose()?;

    let pm_update = payment_method::PaymentMethodUpdate::ConnectorMandateDetailsUpdate {
        connector_mandate_details: connector_mandate_details_value.map(Secret::new),
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
    };

    db.update_payment_method(key_store, pm, pm_update, storage_scheme, compat_action)
        .await
        .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn update_payment_method_connector_mandate_details_and_network_token_data(
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    connector_mandate_details: Option<CommonMandateReference>,
    network_token_requestor_reference_id: Option<String>,
    network_token_locker_id: Option<String>,
    pm_network_token_data_encrypted: Option<Encryptable<Secret<serde_json::Value>>>,
    storage_scheme: MerchantStorageScheme,
    initiator: Option<&domain::Initiator>,
    compat_action: Option<domain::PaymentMethodCompatAction>,
) -> errors::CustomResult<(), errors::VaultError> {
    let connector_mandate_details_value = connector_mandate_details
        .map(|common_mandate| {
            common_mandate.get_mandate_details_value().map_err(|err| {
                router_env::logger::error!("Failed to get get_mandate_details_value : {:?}", err);
                errors::VaultError::UpdateInPaymentMethodTableFailed
            })
        })
        .transpose()?;
    let pm_update = payment_method::PaymentMethodUpdate::AdditionalDataUpdate {
        locker_id: None,
        locker_fingerprint_id: None,
        payment_method_data: None,
        status: None,
        payment_method: None,
        payment_method_type: None,
        payment_method_issuer: None,
        network_token_requestor_reference_id,
        network_token_locker_id,
        network_token_payment_method_data: pm_network_token_data_encrypted.map(Into::into),
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
        metadata: None,
        last_used_at: None,
        connector_mandate_details: connector_mandate_details_value.map(Box::new),
        network_tokenization_data: None, // setting this to None as write path will be introduced in a later PR
        connector_payment_method_details: Box::new(None),
    };

    db.update_payment_method(key_store, pm, pm_update, storage_scheme, compat_action)
        .await
        .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[cfg(feature = "v1")]
pub async fn update_payment_method_network_transaction_link_id(
    key_store: &domain::MerchantKeyStore,
    db: &dyn db::StorageInterface,
    pm: domain::PaymentMethod,
    network_transaction_link_id: Option<String>,
    storage_scheme: MerchantStorageScheme,
    initiator: Option<&domain::Initiator>,
    compat_action: Option<domain::PaymentMethodCompatAction>,
) -> errors::CustomResult<(), errors::VaultError> {
    let pm_update = payment_method::PaymentMethodUpdate::NetworkTransactionLinkIdUpdate {
        network_transaction_link_id,
        last_modified_by: initiator
            .and_then(|initiator| initiator.to_created_by())
            .map(|last_modified_by| last_modified_by.to_string()),
    };

    db.update_payment_method(key_store, pm, pm_update, storage_scheme, compat_action)
        .await
        .change_context(errors::VaultError::UpdateInPaymentMethodTableFailed)?;
    Ok(())
}

#[instrument(skip_all)]
pub async fn get_card_from_vault<'a>(
    state: &'a routes::SessionState,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    card_reference: &'a str,
) -> errors::CustomResult<LockerCardResponse, errors::VaultError> {
    let locker = &state.conf.locker;
    let jwekey = &state.conf.jwekey.get_inner();

    if !locker.mock_locker {
        let payload = payment_methods::CardReqBody {
            merchant_id: merchant_id.to_owned(),
            merchant_customer_id: customer_id.to_owned(),
            card_reference: card_reference.to_string(),
        };

        let get_card_resp: payment_methods::RetrieveCardResp = payment_methods::call_vault_api(
            state,
            jwekey,
            locker,
            &payload,
            router_consts::LOCKER_RETRIEVE_CARD_PATH,
            state.tenant.tenant_id.clone(),
            state.request_id.clone(),
        )
        .await
        .change_context(errors::VaultError::FetchCardFailed)
        .attach_printable("Making get card request failed")?;

        let retrieve_card_resp = get_card_resp
            .payload
            .get_required_value("RetrieveCardRespPayload")
            .change_context(errors::VaultError::FetchCardFailed)?;

        Ok(LockerCardResponse::new(
            retrieve_card_resp
                .card
                .get_required_value("Card")
                .change_context(errors::VaultError::FetchCardFailed)?,
            retrieve_card_resp.metadata,
        ))
    } else {
        let (get_card_resp, _) = mock_get_card(&*state.store, card_reference).await?;

        Ok(LockerCardResponse::new(
            payment_methods::mk_get_card_response(get_card_resp)
                .change_context(errors::VaultError::ResponseDeserializationFailed)?,
            None,
        ))
    }
}

#[instrument(skip_all)]
pub async fn delete_card_from_vault(
    state: &routes::SessionState,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    card_reference: &str,
) -> errors::CustomResult<payment_methods::DeleteCardResp, errors::VaultError> {
    let locker = &state.conf.locker;
    let jwekey = &state.conf.jwekey.get_inner();

    if !locker.mock_locker {
        let payload = payment_methods::CardReqBody {
            merchant_id: merchant_id.to_owned(),
            merchant_customer_id: customer_id.to_owned(),
            card_reference: card_reference.to_string(),
        };

        payment_methods::call_vault_api(
            state,
            jwekey,
            locker,
            &payload,
            router_consts::LOCKER_DELETE_CARD_PATH,
            state.tenant.tenant_id.clone(),
            state.request_id.clone(),
        )
        .await
        .change_context(errors::VaultError::DeleteCardFailed)
        .attach_printable("Making delete card request failed")
    } else {
        Ok(mock_delete_card_hs(&*state.store, card_reference)
            .await
            .change_context(errors::VaultError::DeleteCardFailed)?)
    }
}

#[cfg(feature = "v1")]
pub async fn update_metadata_changed_card_in_vault(
    state: &routes::SessionState,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    old_card_reference: &str,
    locker_req: &payment_methods::StoreLockerReq,
) -> errors::CustomResult<payment_methods::StoreCardRespPayload, errors::VaultError> {
    delete_card_from_vault(state, customer_id, merchant_id, old_card_reference).await?;
    add_card_to_vault(state, locker_req, customer_id).await
}

///Mock api for local testing
pub async fn mock_call_to_locker_hs(
    db: &dyn db::StorageInterface,
    card_id: &str,
    payload: &payment_methods::StoreLockerReq,
    card_cvc: Option<String>,
    payment_method_id: Option<String>,
    customer_id: Option<&id_type::CustomerId>,
) -> errors::CustomResult<payment_methods::StoreCardResp, errors::VaultError> {
    let mut locker_mock_up = storage::LockerMockUpNew {
        card_id: card_id.to_string(),
        external_id: common_utils::generate_uuid_v4().to_string(),
        card_fingerprint: common_utils::generate_uuid_v4().to_string(),
        card_global_fingerprint: common_utils::generate_uuid_v4().to_string(),
        merchant_id: id_type::MerchantId::default(),
        card_number: "4111111111111111".to_string(),
        card_exp_year: "2099".to_string(),
        card_exp_month: "12".to_string(),
        card_cvc,
        payment_method_id,
        customer_id: customer_id.map(ToOwned::to_owned),
        name_on_card: None,
        nickname: None,
        enc_card_data: None,
    };
    locker_mock_up = match payload {
        payment_methods::StoreLockerReq::LockerCard(store_card_req) => storage::LockerMockUpNew {
            merchant_id: store_card_req.merchant_id.to_owned(),
            card_number: store_card_req.card.card_number.peek().to_string(),
            card_exp_year: store_card_req.card.card_exp_year.peek().to_string(),
            card_exp_month: store_card_req.card.card_exp_month.peek().to_string(),
            name_on_card: store_card_req.card.name_on_card.to_owned().expose_option(),
            nickname: store_card_req.card.nick_name.to_owned(),
            ..locker_mock_up
        },
        payment_methods::StoreLockerReq::LockerGeneric(store_generic_req) => {
            storage::LockerMockUpNew {
                merchant_id: store_generic_req.merchant_id.to_owned(),
                enc_card_data: Some(store_generic_req.enc_data.to_owned()),
                ..locker_mock_up
            }
        }
    };

    let response = db
        .insert_locker_mock_up(locker_mock_up)
        .await
        .change_context(errors::VaultError::SaveCardFailed)?;
    let payload = payment_methods::StoreCardRespPayload {
        card_reference: response.card_id,
        duplication_check: None,
    };
    Ok(payment_methods::StoreCardResp {
        status: "Ok".to_string(),
        error_code: None,
        error_message: None,
        payload: Some(payload),
    })
}

#[instrument(skip_all)]
pub async fn mock_get_card(
    db: &dyn db::StorageInterface,
    card_id: &str,
) -> errors::CustomResult<(payment_methods::GetCardResponse, Option<String>), errors::VaultError> {
    let locker_mock_up = db
        .find_locker_by_card_id(card_id)
        .await
        .change_context(errors::VaultError::FetchCardFailed)?;
    let add_card_response = payment_methods::AddCardResponse {
        card_id: locker_mock_up
            .payment_method_id
            .unwrap_or(locker_mock_up.card_id),
        external_id: locker_mock_up.external_id,
        card_fingerprint: locker_mock_up.card_fingerprint.into(),
        card_global_fingerprint: locker_mock_up.card_global_fingerprint.into(),
        merchant_id: Some(locker_mock_up.merchant_id),
        card_number: cards::CardNumber::try_from(locker_mock_up.card_number)
            .change_context(errors::VaultError::ResponseDeserializationFailed)
            .attach_printable("Invalid card number format from the mock locker")
            .map(Some)?,
        card_exp_year: Some(locker_mock_up.card_exp_year.into()),
        card_exp_month: Some(locker_mock_up.card_exp_month.into()),
        name_on_card: locker_mock_up.name_on_card.map(|card| card.into()),
        nickname: locker_mock_up.nickname,
        customer_id: locker_mock_up.customer_id,
        duplicate: locker_mock_up.duplicate,
    };
    Ok((
        payment_methods::GetCardResponse {
            card: add_card_response,
        },
        locker_mock_up.card_cvc,
    ))
}

#[instrument(skip_all)]
pub async fn mock_get_payment_method(
    state: &routes::SessionState,
    key_store: &domain::MerchantKeyStore,
    card_id: &str,
) -> errors::CustomResult<payment_methods::GetPaymentMethodResponse, errors::VaultError> {
    let db = &*state.store;
    let locker_mock_up = db
        .find_locker_by_card_id(card_id)
        .await
        .change_context(errors::VaultError::FetchPaymentMethodFailed)?;
    let dec_data = if let Some(e) = locker_mock_up.enc_card_data {
        decode_and_decrypt_locker_data(state, key_store, e).await
    } else {
        Err(report!(errors::VaultError::FetchPaymentMethodFailed))
    }?;
    let payment_method_response = payment_methods::AddPaymentMethodResponse {
        payment_method_id: locker_mock_up
            .payment_method_id
            .unwrap_or(locker_mock_up.card_id),
        external_id: locker_mock_up.external_id,
        merchant_id: Some(locker_mock_up.merchant_id.to_owned()),
        nickname: locker_mock_up.nickname,
        customer_id: locker_mock_up.customer_id,
        duplicate: locker_mock_up.duplicate,
        payment_method_data: dec_data,
    };
    Ok(payment_methods::GetPaymentMethodResponse {
        payment_method: payment_method_response,
    })
}

#[instrument(skip_all)]
pub async fn mock_delete_card_hs(
    db: &dyn db::StorageInterface,
    card_id: &str,
) -> errors::CustomResult<payment_methods::DeleteCardResp, errors::VaultError> {
    db.delete_locker_mock_up(card_id)
        .await
        .change_context(errors::VaultError::FetchCardFailed)?;
    Ok(payment_methods::DeleteCardResp {
        status: "Ok".to_string(),
        error_code: None,
        error_message: None,
    })
}

#[instrument(skip_all)]
pub async fn mock_delete_card(
    db: &dyn db::StorageInterface,
    card_id: &str,
) -> errors::CustomResult<payment_methods::DeleteCardResponse, errors::VaultError> {
    let locker_mock_up = db
        .delete_locker_mock_up(card_id)
        .await
        .change_context(errors::VaultError::FetchCardFailed)?;
    Ok(payment_methods::DeleteCardResponse {
        card_id: Some(locker_mock_up.card_id),
        external_id: Some(locker_mock_up.external_id),
        card_isin: None,
        status: "Ok".to_string(),
    })
}
//------------------------------------------------------------------------------
pub fn get_banks(
    state: &routes::SessionState,
    pm_type: common_enums::enums::PaymentMethodType,
    connectors: Vec<String>,
) -> Result<Vec<BankCodeResponse>, errors::ApiErrorResponse> {
    let mut bank_names_hm: HashMap<String, HashSet<common_enums::enums::BankNames>> =
        HashMap::new();

    if matches!(
        pm_type,
        api_enums::PaymentMethodType::Giropay | api_enums::PaymentMethodType::Sofort
    ) {
        Ok(vec![BankCodeResponse {
            bank_name: vec![],
            eligible_connectors: connectors,
        }])
    } else {
        let mut bank_code_responses = vec![];
        for connector in &connectors {
            if let Some(connector_bank_names) = state.conf.bank_config.0.get(&pm_type) {
                if let Some(connector_hash_set) = connector_bank_names.0.get(connector) {
                    bank_names_hm.insert(connector.clone(), connector_hash_set.banks.clone());
                } else {
                    logger::error!("Could not find any configured connectors for payment_method -> {pm_type} for connector -> {connector}");
                }
            } else {
                logger::error!("Could not find any configured banks for payment_method -> {pm_type} for connector -> {connector}");
            }
        }

        let vector_of_hashsets = bank_names_hm
            .values()
            .map(|bank_names_hashset| bank_names_hashset.to_owned())
            .collect::<Vec<_>>();

        let mut common_bank_names = HashSet::new();
        if let Some(first_element) = vector_of_hashsets.first() {
            common_bank_names = vector_of_hashsets
                .iter()
                .skip(1)
                .fold(first_element.to_owned(), |acc, hs| {
                    acc.intersection(hs).copied().collect()
                });
        }

        if !common_bank_names.is_empty() {
            bank_code_responses.push(BankCodeResponse {
                bank_name: common_bank_names.clone().into_iter().collect(),
                eligible_connectors: connectors.clone(),
            });
        }

        for connector in connectors {
            if let Some(all_bank_codes_for_connector) = bank_names_hm.get(&connector) {
                let remaining_bank_codes: HashSet<_> = all_bank_codes_for_connector
                    .difference(&common_bank_names)
                    .collect();

                if !remaining_bank_codes.is_empty() {
                    bank_code_responses.push(BankCodeResponse {
                        bank_name: remaining_bank_codes
                            .into_iter()
                            .map(|ele| ele.to_owned())
                            .collect(),
                        eligible_connectors: vec![connector],
                    })
                }
            } else {
                logger::error!("Could not find any configured banks for payment_method -> {pm_type} for connector -> {connector}");
            }
        }
        Ok(bank_code_responses)
    }
}

pub fn get_val(str: String, val: &serde_json::Value) -> Option<String> {
    str.split('.')
        .try_fold(val, |acc, x| acc.get(x))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

// ---------------------------------------------------------------------------
// Shared context returned by `build_merchant_enabled_pms_context`
// ---------------------------------------------------------------------------

#[cfg(feature = "v1")]
pub struct MerchantEnabledPmsContext {
    pub payment_experiences_consolidated_hm: HashMap<
        api_enums::PaymentMethod,
        HashMap<api_enums::PaymentMethodType, HashMap<api_enums::PaymentExperience, Vec<String>>>,
    >,
    pub card_networks_consolidated_hm: HashMap<
        api_enums::PaymentMethod,
        HashMap<api_enums::PaymentMethodType, HashMap<api_enums::CardNetwork, Vec<String>>>,
    >,
    pub banks_consolidated_hm: HashMap<api_enums::PaymentMethodType, Vec<String>>,
    pub bank_debits_consolidated_hm: HashMap<api_enums::PaymentMethodType, Vec<String>>,
    pub bank_transfer_consolidated_hm: HashMap<api_enums::PaymentMethodType, Vec<String>>,
    pub required_fields_hm: HashMap<
        api_enums::PaymentMethod,
        HashMap<api_enums::PaymentMethodType, HashMap<String, RequiredFieldInfo>>,
    >,
    pub pmt_to_auth_connector:
        HashMap<enums::PaymentMethod, HashMap<enums::PaymentMethodType, String>>,
    pub connector_supports_installments: bool,
    pub collect_shipping_details_from_wallets: Option<bool>,
    pub collect_billing_details_from_wallets: Option<bool>,
    pub sdk_next_action: api_models::payments::SdkNextAction,
}

#[cfg(feature = "v1")]
impl MerchantEnabledPmsContext {
    /// Collects all unique eligible connectors across all payment methods in the context.
    pub fn get_eligible_connectors(&self) -> HashSet<String> {
        let mut connectors = HashSet::new();

        for pmt_map in self.payment_experiences_consolidated_hm.values() {
            for pe_map in pmt_map.values() {
                for conn_list in pe_map.values() {
                    connectors.extend(conn_list.iter().cloned());
                }
            }
        }

        for pmt_map in self.card_networks_consolidated_hm.values() {
            for cn_map in pmt_map.values() {
                for conn_list in cn_map.values() {
                    connectors.extend(conn_list.iter().cloned());
                }
            }
        }

        for conn_list in self.banks_consolidated_hm.values() {
            connectors.extend(conn_list.iter().cloned());
        }

        for conn_list in self.bank_debits_consolidated_hm.values() {
            connectors.extend(conn_list.iter().cloned());
        }

        for conn_list in self.bank_transfer_consolidated_hm.values() {
            connectors.extend(conn_list.iter().cloned());
        }

        connectors
    }

    /// Converts `payment_experiences_consolidated_hm` → client PM entries (wallet, pay_later, upi, …)
    pub fn payment_experience_pms_for_client(
        &self,
        customer_acceptance_support_config: &settings::CustomerAcceptanceSupportConfig,
    ) -> Vec<ResponsePaymentMethodsEnabledForClient> {
        let mut out = vec![];
        for (payment_method, pmt_map) in &self.payment_experiences_consolidated_hm {
            for (payment_method_type, pe_map) in pmt_map {
                let payment_experience_types: Vec<api_enums::PaymentExperience> =
                    pe_map.keys().copied().collect();

                let is_wallet = *payment_method == api_enums::PaymentMethod::Wallet
                    || *payment_method == api_enums::PaymentMethod::PayLater;

                out.push(ResponsePaymentMethodsEnabledForClient {
                    payment_method: *payment_method,
                    payment_method_type: *payment_method_type,
                    data: None,
                    payment_experience: Some(payment_experience_types),
                    collect_shipping_details_from_wallets: is_wallet
                        .then_some(self.collect_shipping_details_from_wallets)
                        .flatten(),
                    collect_billing_details_from_wallets: is_wallet
                        .then_some(self.collect_billing_details_from_wallets)
                        .flatten(),
                    customer_acceptance_support: customer_acceptance_support_config
                        .get_customer_acceptance_support(*payment_method, *payment_method_type),
                });
            }
        }
        out
    }

    /// Converts `card_networks_consolidated_hm` → client PM entries with network data only for cards.
    pub fn card_network_pms_for_client(
        &self,
        customer_acceptance_support_config: &settings::CustomerAcceptanceSupportConfig,
    ) -> Vec<ResponsePaymentMethodsEnabledForClient> {
        let mut out = vec![];
        for (payment_method, pmt_map) in &self.card_networks_consolidated_hm {
            for (payment_method_type, card_network_hashmap) in pmt_map {
                // Preserve enabled non-card methods even when no payment experience is
                // configured, but do not expose their incidental card-network metadata.
                let data = matches!(
                    payment_method,
                    api_enums::PaymentMethod::Card | api_enums::PaymentMethod::CardRedirect
                )
                .then(|| PaymentMethodSubtypeSpecificDataForClient::Card {
                    card_networks: card_network_hashmap.keys().cloned().collect(),
                });

                out.push(ResponsePaymentMethodsEnabledForClient {
                    payment_method: *payment_method,
                    payment_method_type: *payment_method_type,
                    data,
                    payment_experience: None,
                    collect_shipping_details_from_wallets: None,
                    collect_billing_details_from_wallets: None,
                    customer_acceptance_support: customer_acceptance_support_config
                        .get_customer_acceptance_support(*payment_method, *payment_method_type),
                });
            }
        }
        out
    }

    /// Converts `banks_consolidated_hm` → client PM entries (bank_redirect)
    pub fn bank_redirect_pms_for_client(
        &self,
        state: &routes::SessionState,
    ) -> errors::RouterResult<Vec<ResponsePaymentMethodsEnabledForClient>> {
        let mut out = vec![];
        for (payment_method_type, connectors) in &self.banks_consolidated_hm {
            let bank_names = get_banks(state, *payment_method_type, connectors.clone())?;
            let bank_names_list: Vec<common_enums::BankNames> = bank_names
                .into_iter()
                .flat_map(|bank_code_response| bank_code_response.bank_name)
                .collect();

            out.push(ResponsePaymentMethodsEnabledForClient {
                payment_method: api_enums::PaymentMethod::BankRedirect,
                payment_method_type: *payment_method_type,
                data: if bank_names_list.is_empty() {
                    None
                } else {
                    Some(PaymentMethodSubtypeSpecificDataForClient::Bank {
                        bank_names: bank_names_list,
                    })
                },
                payment_experience: None,
                collect_shipping_details_from_wallets: None,
                collect_billing_details_from_wallets: None,
                customer_acceptance_support: state
                    .conf
                    .customer_acceptance_support
                    .get_customer_acceptance_support(
                        api_enums::PaymentMethod::BankRedirect,
                        *payment_method_type,
                    ),
            });
        }
        Ok(out)
    }

    /// Converts `bank_debits_consolidated_hm` → client PM entries (bank_debit)
    pub fn bank_debit_pms_for_client(
        &self,
        customer_acceptance_support_config: &settings::CustomerAcceptanceSupportConfig,
    ) -> Vec<ResponsePaymentMethodsEnabledForClient> {
        self.bank_debits_consolidated_hm
            .keys()
            .map(
                |payment_method_type| ResponsePaymentMethodsEnabledForClient {
                    payment_method: api_enums::PaymentMethod::BankDebit,
                    payment_method_type: *payment_method_type,
                    data: None,
                    payment_experience: None,
                    collect_shipping_details_from_wallets: None,
                    collect_billing_details_from_wallets: None,
                    customer_acceptance_support: customer_acceptance_support_config
                        .get_customer_acceptance_support(
                            api_enums::PaymentMethod::BankDebit,
                            *payment_method_type,
                        ),
                },
            )
            .collect()
    }

    /// Converts `bank_transfer_consolidated_hm` → client PM entries (bank_transfer)
    pub fn bank_transfer_pms_for_client(
        &self,
        customer_acceptance_support_config: &settings::CustomerAcceptanceSupportConfig,
    ) -> Vec<ResponsePaymentMethodsEnabledForClient> {
        self.bank_transfer_consolidated_hm
            .keys()
            .map(
                |payment_method_type| ResponsePaymentMethodsEnabledForClient {
                    payment_method: api_enums::PaymentMethod::BankTransfer,
                    payment_method_type: *payment_method_type,
                    data: None,
                    payment_experience: None,
                    collect_shipping_details_from_wallets: None,
                    collect_billing_details_from_wallets: None,
                    customer_acceptance_support: customer_acceptance_support_config
                        .get_customer_acceptance_support(
                            api_enums::PaymentMethod::BankTransfer,
                            *payment_method_type,
                        ),
                },
            )
            .collect()
    }
}

#[cfg(feature = "v1")]
async fn payment_method_filter_graph(
    state: &routes::SessionState,
    merchant_id: &id_type::MerchantId,
    profile_id: &id_type::ProfileId,
    accounts: &domain::MerchantConnectorAccountsWithoutEncrypted,
) -> errors::RouterResult<std::sync::Arc<cgraph::ConstraintGraph<dir::DirValue>>> {
    let key = format!(
        "pm_filters_cgraph_{}_{}",
        merchant_id.get_string_repr(),
        profile_id.get_string_repr()
    );
    if let Some(graph) = get_merchant_pm_filter_graph(state, &key).await {
        return Ok(graph);
    }

    let mut builder = cgraph::ConstraintGraphBuilder::new();
    for mca in accounts
        .iter()
        .filter(|mca| mca.connector_type == ConnectorType::PaymentProcessor)
    {
        let Ok(domain_id) = builder.make_domain(
            mca.get_id().get_string_repr().to_string(),
            mca.connector_name.as_str(),
        ) else {
            logger::error!("Failed to construct domain for list payment methods");
            return Err(errors::ApiErrorResponse::InternalServerError.into());
        };
        let Some(payment_methods) = &mca.payment_methods_enabled else {
            continue;
        };
        if let Err(e) = make_pm_graph(
            &mut builder,
            domain_id,
            payment_methods,
            mca.connector_name.clone(),
            &state.conf.pm_filters,
            &state.conf.mandates.supported_payment_methods,
            &state.conf.mandates.update_mandate_supported,
        ) {
            logger::error!("Failed to construct constraint graph for list payment methods {e:?}");
        }
    }
    Ok(refresh_pm_filters_cache(state, &key, builder.build()).await)
}

/// Runs the two-gate PM filter pipeline (Euclid cgraph + session flow routing)
/// and builds all consolidated hashmaps needed to assemble a PM list response.
///
/// Both the legacy `list_payment_methods` and the new `list_payment_methods_client`
/// endpoint call this function and then assemble their own response types from the
/// returned `MerchantEnabledPmsContext`.
#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn build_merchant_enabled_pms_context(
    state: &routes::SessionState,
    platform: &domain::Platform,
    business_profile: &Profile,
    payment_intent: Option<&storage::PaymentIntent>,
    payment_attempt: Option<&storage::PaymentAttempt>,
    billing_address: Option<&domain::Address>,
    shipping_address: Option<&domain::Address>,
    customer: Option<&hyperswitch_domain_models::customer::Customer>,
    is_cit_transaction: bool,
) -> errors::RouterResult<MerchantEnabledPmsContext> {
    let db = &*state.store;
    let auto_fallback_capture_method = business_profile.auto_fallback_capture_method;

    // --- Load all MCAs and filter by connector type ---
    let profile_id = business_profile.get_id().clone();

    let all_mcas = state
        .accounts_store
        .list_enabled_merchant_connector_accounts_without_encrypted_by_merchant_id_profile_id(
            platform.get_processor().get_account().get_id(),
            &profile_id,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)?;

    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id())
        .with_profile_id(profile_id.clone());

    let filtered_mcas = all_mcas
        .clone()
        .filter_by_connector_type(ConnectorType::PaymentProcessor);

    logger::debug!(mca_before_filtering=?filtered_mcas);

    let mut response: Vec<ResponsePaymentMethodIntermediate> = vec![];

    // ---- Gate 1: Euclid constraint graph ----
    let graph = payment_method_filter_graph(
        state,
        platform.get_processor().get_account().get_id(),
        &profile_id,
        &filtered_mcas,
    )
    .await?;

    let mut req = api::PaymentMethodListRequest::default();

    for mca in &filtered_mcas {
        let Some(payment_methods) = &mca.payment_methods_enabled else {
            continue;
        };
        filter_payment_methods(
            &graph,
            mca.get_id(),
            payment_methods,
            &mut req,
            &mut response,
            payment_intent,
            payment_attempt,
            billing_address,
            mca.connector_name.clone(),
            &state.conf,
            auto_fallback_capture_method,
        )
        .await?;
    }

    logger::info!(
        "The Payment Methods available after Constraint Graph filtering are {:?}",
        response
    );

    // ---- Gate 2: Session flow routing + pm_auth Redis write + attempt write-back ----

    let mut pmt_to_auth_connector: HashMap<
        enums::PaymentMethod,
        HashMap<enums::PaymentMethodType, String>,
    > = HashMap::new();

    if let Some((payment_attempt, payment_intent)) =
        payment_attempt.as_ref().zip(payment_intent.as_ref())
    {
        let pre_routing_disabled_pm_pmt_key = &platform
            .get_processor()
            .get_account()
            .get_id()
            .get_pre_routing_disabled_pm_pmt_key();

        let skip_pre_routing =
            load_skip_pre_routing_config(state, pre_routing_disabled_pm_pmt_key.to_string()).await;

        let routing_enabled_pms = &router_consts::ROUTING_ENABLED_PAYMENT_METHODS;
        let routing_enabled_pm_types = &router_consts::ROUTING_ENABLED_PAYMENT_METHOD_TYPES;

        let mut chosen = api::SessionConnectorDatas::new(Vec::new());
        for intermediate in &response {
            if perform_pre_routing(
                routing_enabled_pms,
                routing_enabled_pm_types,
                &intermediate.payment_method,
                &intermediate.payment_method_type,
                &skip_pre_routing,
            ) {
                let merchant_connector_id = id_type::MerchantConnectorAccountId::wrap(
                    intermediate.merchant_connector_id.clone(),
                )
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "invalid merchant_connector_id received in payment methods list",
                )?;

                let connector_data = helpers::get_connector_data_with_token(
                    state,
                    intermediate.connector.to_string(),
                    Some(merchant_connector_id),
                    intermediate.payment_method_type,
                )
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("invalid connector name received")?;

                chosen.push(api::SessionConnectorData {
                    payment_method_sub_type: intermediate.payment_method_type,
                    payment_method_type: intermediate.payment_method,
                    connector: connector_data,
                    business_sub_label: None,
                });
            }
        }

        let sfr = SessionFlowRoutingInput {
            state,
            country: billing_address.and_then(|ad| ad.country),
            key_store: platform.get_processor().get_key_store(),
            merchant_account: platform.get_processor().get_account(),
            payment_attempt,
            payment_intent,
            chosen,
        };
        let (result, routing_approach) = routing::perform_session_flow_routing(
            sfr,
            business_profile,
            &dimensions,
            &enums::TransactionType::Payment,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("error performing session flow routing")?;

        response.retain(|intermediate| {
            if !perform_pre_routing(
                routing_enabled_pms,
                routing_enabled_pm_types,
                &intermediate.payment_method,
                &intermediate.payment_method_type,
                &skip_pre_routing,
            ) {
                return true;
            }

            if let Some(choice) = result.get(&intermediate.payment_method_type) {
                if let Some(first_routable_connector) = choice.first() {
                    intermediate.connector
                        == first_routable_connector
                            .connector
                            .connector_name
                            .to_string()
                        && first_routable_connector
                            .connector
                            .merchant_connector_id
                            .as_ref()
                            .map(|merchant_connector_id| {
                                *merchant_connector_id.get_string_repr()
                                    == intermediate.merchant_connector_id
                            })
                            .unwrap_or_default()
                } else {
                    false
                }
            } else {
                false
            }
        });

        let mut routing_info: storage::PaymentRoutingInfo = payment_attempt
            .straight_through_algorithm
            .clone()
            .map(|val| val.parse_value("PaymentRoutingInfo"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid PaymentRoutingInfo format found in payment attempt")?
            .unwrap_or(storage::PaymentRoutingInfo {
                algorithm: None,
                pre_routing_results: None,
            });

        let mut pre_routing_results: HashMap<
            api_enums::PaymentMethodType,
            storage::PreRoutingConnectorChoice,
        > = HashMap::new();

        for (pm_type, routing_choice) in result {
            let mut routable_choice_list = vec![];
            for choice in routing_choice {
                let routable_choice = routing_types::RoutableConnectorChoice {
                    choice_kind: routing_types::RoutableChoiceKind::FullStruct,
                    connector: choice
                        .connector
                        .connector_name
                        .to_string()
                        .parse::<api_enums::RoutableConnectors>()
                        .change_context(errors::ApiErrorResponse::InternalServerError)?,
                    merchant_connector_id: choice.connector.merchant_connector_id.clone(),
                };
                routable_choice_list.push(routable_choice);
            }
            pre_routing_results.insert(
                pm_type,
                storage::PreRoutingConnectorChoice::Multiple(routable_choice_list),
            );
        }

        let redis_conn = db
            .get_redis_conn()
            .map_err(|redis_error| logger::error!(?redis_error))
            .ok();

        let mut val = Vec::new();

        for (payment_method_type, routable_connector_choice) in &pre_routing_results {
            let routable_connector_list = match routable_connector_choice {
                storage::PreRoutingConnectorChoice::Single(routable_connector) => {
                    vec![routable_connector.clone()]
                }
                storage::PreRoutingConnectorChoice::Multiple(routable_connector_list) => {
                    routable_connector_list.clone()
                }
            };

            let first_routable_connector = routable_connector_list
                .first()
                .ok_or(errors::ApiErrorResponse::IncorrectPaymentMethodConfiguration)?;

            let matched_mca = filtered_mcas.iter().find(|m| {
                first_routable_connector.merchant_connector_id.as_ref() == Some(&m.get_id())
            });

            if let Some(m) = matched_mca {
                let pm_auth_config = m
                    .pm_auth_config
                    .as_ref()
                    .map(|config| {
                        serde_json::from_value::<PaymentMethodAuthConfig>(config.clone().expose())
                            .change_context(errors::StorageError::DeserializationFailed)
                            .attach_printable("Failed to deserialize Payment Method Auth config")
                    })
                    .transpose()
                    .unwrap_or_else(|error| {
                        logger::error!(?error);
                        None
                    });

                if let Some(config) = pm_auth_config {
                    for inner_config in config.enabled_payment_methods.iter() {
                        let is_active_mca = all_mcas
                            .iter()
                            .any(|mca| mca.get_id() == inner_config.mca_id);

                        if inner_config.payment_method_type == *payment_method_type && is_active_mca
                        {
                            let pm = pmt_to_auth_connector
                                .get(&inner_config.payment_method)
                                .cloned();

                            let inner_map = if let Some(mut inner_map) = pm {
                                inner_map.insert(
                                    *payment_method_type,
                                    inner_config.connector_name.clone(),
                                );
                                inner_map
                            } else {
                                HashMap::from([(
                                    *payment_method_type,
                                    inner_config.connector_name.clone(),
                                )])
                            };

                            pmt_to_auth_connector.insert(inner_config.payment_method, inner_map);
                            val.push(inner_config.clone());
                        }
                    }
                };
            }
        }

        let pm_auth_key = payment_intent.payment_id.get_pm_auth_key();
        let redis_expiry = state.conf.payment_method_auth.get_inner().redis_expiry;

        if let Some(rc) = redis_conn {
            rc.serialize_and_set_key_with_expiry(&pm_auth_key.as_str().into(), val, redis_expiry)
                .await
                .attach_printable("Failed to store pm auth data in redis")
                .unwrap_or_else(|error| {
                    logger::error!(?error);
                })
        };

        routing_info.pre_routing_results = Some(pre_routing_results);

        let encoded = routing_info
            .encode_to_value()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Unable to serialize payment routing info to value")?;

        let attempt_update = storage::PaymentAttemptUpdate::UpdateTrackers {
            payment_token: None,
            connector: None,
            account_information: None,
            straight_through_algorithm: Some(encoded),
            amount_capturable: None,
            updated_by: platform
                .get_processor()
                .get_account()
                .storage_scheme
                .to_string(),
            merchant_connector_id: None,
            surcharge_amount: None,
            tax_amount: None,
            routing_approach,
            is_stored_credential: None,
        };

        state
            .store
            .update_payment_attempt_with_attempt_id(
                (*payment_attempt).clone(),
                attempt_update,
                platform.get_processor().get_storage_scheme(),
                platform.get_processor().get_key_store(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)?;
    }

    logger::info!("Payment methods after session flow routing: {:?}", response);

    // ---- Required-fields billing address config ----
    let billing_address_for_req = business_profile
        .use_billing_as_payment_method_billing
        .unwrap_or(true)
        .then_some(billing_address)
        .flatten();

    let req_for_required_fields = api_models::payments::PaymentsRequest::foreign_try_from((
        payment_attempt,
        payment_intent,
        shipping_address,
        billing_address_for_req,
        customer,
    ))?;
    let req_val = serde_json::to_value(req_for_required_fields).ok();

    logger::debug!(filtered_payment_methods=?response);

    // ---- Hashmap consolidation ----
    let mut payment_experiences_consolidated_hm: HashMap<
        api_enums::PaymentMethod,
        HashMap<api_enums::PaymentMethodType, HashMap<api_enums::PaymentExperience, Vec<String>>>,
    > = HashMap::new();

    let mut card_networks_consolidated_hm: HashMap<
        api_enums::PaymentMethod,
        HashMap<api_enums::PaymentMethodType, HashMap<api_enums::CardNetwork, Vec<String>>>,
    > = HashMap::new();

    let mut banks_consolidated_hm: HashMap<api_enums::PaymentMethodType, Vec<String>> =
        HashMap::new();
    let mut bank_debits_consolidated_hm: HashMap<api_enums::PaymentMethodType, Vec<String>> =
        HashMap::new();
    let mut bank_transfer_consolidated_hm: HashMap<api_enums::PaymentMethodType, Vec<String>> =
        HashMap::new();

    let mut required_fields_hm = HashMap::<
        api_enums::PaymentMethod,
        HashMap<api_enums::PaymentMethodType, HashMap<String, RequiredFieldInfo>>,
    >::new();

    for element in response.clone() {
        let payment_method = element.payment_method;
        let payment_method_type = element.payment_method_type;
        let connector = element.connector.clone();

        let connector_variant = api_enums::Connector::from_str(connector.as_str())
            .change_context(errors::ConnectorError::InvalidConnectorName)
            .change_context(errors::ApiErrorResponse::InvalidDataValue {
                field_name: "connector".into(),
            })
            .attach_printable_lazy(|| format!("unable to parse connector name {connector:?}"))?;
        state.conf.required_fields.0.get(&payment_method).map(
            |required_fields_hm_for_each_payment_method_type| {
                required_fields_hm_for_each_payment_method_type
                    .0
                    .get(&payment_method_type)
                    .map(|required_fields_hm_for_each_connector| {
                        required_fields_hm.entry(payment_method).or_default();
                        required_fields_hm_for_each_connector
                            .fields
                            .get(&connector_variant)
                            .map(|required_fields_final| {
                                let mut required_fields_hs = required_fields_final.common.clone();
                                if is_cit_transaction {
                                    required_fields_hs
                                        .extend(required_fields_final.mandate.clone());
                                } else {
                                    required_fields_hs
                                        .extend(required_fields_final.non_mandate.clone());
                                }
                                required_fields_hs =
                                    should_collect_shipping_or_billing_details_from_wallet_connector(
                                        payment_method,
                                        element.payment_experience.as_ref(),
                                        business_profile,
                                        required_fields_hs.clone(),
                                    );

                                for (key, val) in &mut required_fields_hs {
                                    let temp = req_val
                                        .as_ref()
                                        .and_then(|r| get_val(key.to_owned(), r));
                                    if let Some(s) = temp {
                                        val.value = Some(s.into())
                                    };
                                }

                                let existing_req_fields_hs = required_fields_hm
                                    .get_mut(&payment_method)
                                    .and_then(|inner_hm| inner_hm.get_mut(&payment_method_type));

                                if let Some(inner_hs) = existing_req_fields_hs {
                                    inner_hs.extend(required_fields_hs);
                                } else {
                                    required_fields_hm
                                        .get_mut(&payment_method)
                                        .map(|inner_hm| {
                                            inner_hm.insert(payment_method_type, required_fields_hs)
                                        });
                                }
                            })
                    })
            },
        );

        if let Some(payment_experience) = element.payment_experience {
            if let Some(payment_method_hm) =
                payment_experiences_consolidated_hm.get_mut(&payment_method)
            {
                if let Some(payment_method_type_hm) =
                    payment_method_hm.get_mut(&payment_method_type)
                {
                    if let Some(vector_of_connectors) =
                        payment_method_type_hm.get_mut(&payment_experience)
                    {
                        vector_of_connectors.push(connector);
                    } else {
                        payment_method_type_hm.insert(payment_experience, vec![connector]);
                    }
                } else {
                    payment_method_hm.insert(
                        payment_method_type,
                        HashMap::from([(payment_experience, vec![connector])]),
                    );
                }
            } else {
                let inner_hm = HashMap::from([(payment_experience, vec![connector])]);
                let payment_method_type_hm = HashMap::from([(payment_method_type, inner_hm)]);
                payment_experiences_consolidated_hm.insert(payment_method, payment_method_type_hm);
            }
        }

        if let Some(card_networks) = element.card_networks {
            if let Some(payment_method_hm) = card_networks_consolidated_hm.get_mut(&payment_method)
            {
                if let Some(payment_method_type_hm) =
                    payment_method_hm.get_mut(&payment_method_type)
                {
                    for card_network in card_networks {
                        if let Some(vector_of_connectors) =
                            payment_method_type_hm.get_mut(&card_network)
                        {
                            let connector = element.connector.clone();
                            vector_of_connectors.push(connector);
                        } else {
                            let connector = element.connector.clone();
                            payment_method_type_hm.insert(card_network, vec![connector]);
                        }
                    }
                } else {
                    let mut inner_hashmap: HashMap<api_enums::CardNetwork, Vec<String>> =
                        HashMap::new();
                    for card_network in card_networks {
                        if let Some(vector_of_connectors) = inner_hashmap.get_mut(&card_network) {
                            let connector = element.connector.clone();
                            vector_of_connectors.push(connector);
                        } else {
                            let connector = element.connector.clone();
                            inner_hashmap.insert(card_network, vec![connector]);
                        }
                    }
                    payment_method_hm.insert(payment_method_type, inner_hashmap);
                }
            } else {
                let mut inner_hashmap: HashMap<api_enums::CardNetwork, Vec<String>> =
                    HashMap::new();
                for card_network in card_networks {
                    if let Some(vector_of_connectors) = inner_hashmap.get_mut(&card_network) {
                        let connector = element.connector.clone();
                        vector_of_connectors.push(connector);
                    } else {
                        let connector = element.connector.clone();
                        inner_hashmap.insert(card_network, vec![connector]);
                    }
                }
                let payment_method_type_hm = HashMap::from([(payment_method_type, inner_hashmap)]);
                card_networks_consolidated_hm.insert(payment_method, payment_method_type_hm);
            }
        }

        if element.payment_method == api_enums::PaymentMethod::BankRedirect {
            let connector = element.connector.clone();
            if let Some(vector_of_connectors) =
                banks_consolidated_hm.get_mut(&element.payment_method_type)
            {
                vector_of_connectors.push(connector);
            } else {
                banks_consolidated_hm.insert(element.payment_method_type, vec![connector]);
            }
        }

        if element.payment_method == api_enums::PaymentMethod::BankDebit {
            let connector = element.connector.clone();
            if let Some(vector_of_connectors) =
                bank_debits_consolidated_hm.get_mut(&element.payment_method_type)
            {
                vector_of_connectors.push(connector);
            } else {
                bank_debits_consolidated_hm.insert(element.payment_method_type, vec![connector]);
            }
        }

        if element.payment_method == api_enums::PaymentMethod::BankTransfer {
            let connector = element.connector.clone();
            if let Some(vector_of_connectors) =
                bank_transfer_consolidated_hm.get_mut(&element.payment_method_type)
            {
                vector_of_connectors.push(connector);
            } else {
                bank_transfer_consolidated_hm.insert(element.payment_method_type, vec![connector]);
            }
        }
    }

    // ---- connector_supports_installments ----
    let currency = payment_intent.and_then(|pi| pi.currency);
    let connector_supports_installments = currency.is_some_and(|cur| {
        filtered_mcas.iter().any(|mca| {
            mca.connector_name
                .parse::<api_enums::Connector>()
                .ok()
                .is_some_and(|connector| {
                    state
                        .conf
                        .installment_config
                        .is_connector_currency_supported(&connector, cur)
                })
        })
    });

    // ---- wallet shipping/billing collect flags ----
    let collect_shipping_details_from_wallets = if business_profile
        .always_collect_shipping_details_from_wallet_connector
        .unwrap_or(false)
    {
        business_profile.always_collect_shipping_details_from_wallet_connector
    } else {
        business_profile.collect_shipping_details_from_wallet_connector
    };

    let collect_billing_details_from_wallets = if business_profile
        .always_collect_billing_details_from_wallet_connector
        .unwrap_or(false)
    {
        business_profile.always_collect_billing_details_from_wallet_connector
    } else {
        business_profile.collect_billing_details_from_wallet_connector
    };

    // ---- sdk_next_action ----
    // Gate on the surcharge MCA `disabled` flag via the shared helper. Fetch is
    // skipped entirely when no surcharge connector is configured on the profile.
    let has_surcharge_processor = match business_profile
        .surcharge_connector_details
        .as_ref()
        .and_then(|details| details.surcharge_connector_id.as_ref())
    {
        Some(surcharge_connector_id) => helpers::fetch_active_surcharge_mca(
            state,
            platform.get_processor().get_account().get_id(),
            platform.get_processor().get_key_store(),
            surcharge_connector_id,
        )
        .await
        .unwrap_or_else(|err| {
            logger::warn!(
                error=?err,
                surcharge_connector_id = %surcharge_connector_id.get_string_repr(),
                "Failed to fetch surcharge MCA for PML; treating as absent"
            );
            None
        })
        .is_some(),
        None => false,
    };

    let offers_enabled =
        match offer_engine::resolve_offer_engine_credential_source(state, &dimensions).await {
            offer_engine::OfferEngineCredentialSource::None => false,
            offer_engine::OfferEngineCredentialSource::Application => {
                offer_engine::OfferEngineCredentialSource::resolve_application_offer_config(state)
                    .is_ok()
            }
            offer_engine::OfferEngineCredentialSource::Merchant => {
                offer_engine::OfferEngineCredentialSource::resolve_merchant_offer_config(
                    state,
                    platform.get_processor().get_account(),
                )
                .is_ok()
            }
        };

    let sdk_next_action = payment_method_utils::get_sdk_next_action_for_payment_method_list(
        state,
        &dimensions,
        payment_intent.and_then(|pi| pi.customer_id.as_ref()),
        has_surcharge_processor,
        offers_enabled,
    )
    .await;

    Ok(MerchantEnabledPmsContext {
        payment_experiences_consolidated_hm,
        card_networks_consolidated_hm,
        banks_consolidated_hm,
        bank_debits_consolidated_hm,
        bank_transfer_consolidated_hm,
        required_fields_hm,
        pmt_to_auth_connector,
        connector_supports_installments,
        collect_shipping_details_from_wallets,
        collect_billing_details_from_wallets,
        sdk_next_action,
    })
}

#[cfg(feature = "v1")]
pub async fn list_payment_methods(
    state: routes::SessionState,
    platform: domain::Platform,
    // Profile resolved during JWT authentication. Used as a fallback to determine
    // the business profile when no client_secret is provided and payment_intent is unavailable.
    auth_profile: Option<Profile>,
    req: api::PaymentMethodListRequest,
) -> errors::RouterResponse<api::PaymentMethodListResponse> {
    let db = &*state.store;
    let payment_intent = if let Some(cs) = &req.client_secret {
        if cs.starts_with("pm_") {
            validate_payment_method_and_client_secret(cs, db, platform.get_provider()).await?;
            None
        } else {
            helpers::verify_payment_intent_time_and_client_secret(
                &state,
                &platform,
                req.client_secret.clone(),
            )
            .await?
        }
    } else {
        None
    };

    let shipping_address = payment_intent
        .as_ref()
        .async_map(|pi| async {
            helpers::get_address_by_id(
                &state,
                pi.shipping_address_id.clone(),
                platform.get_processor().get_key_store(),
                &pi.payment_id,
                platform.get_processor().get_account().get_id(),
                platform.get_processor().get_account().storage_scheme,
            )
            .await
        })
        .await
        .transpose()?
        .flatten();

    let billing_address = payment_intent
        .as_ref()
        .async_map(|pi| async {
            helpers::get_address_by_id(
                &state,
                pi.billing_address_id.clone(),
                platform.get_processor().get_key_store(),
                &pi.payment_id,
                platform.get_processor().get_account().get_id(),
                platform.get_processor().get_account().storage_scheme,
            )
            .await
        })
        .await
        .transpose()?
        .flatten();

    let customer = payment_intent
        .as_ref()
        .async_and_then(|pi| async {
            pi.customer_id
                .as_ref()
                .async_and_then(|cust| async {
                    let use_merchant_reference_id =
                        payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
                            &state,
                            platform.get_provider(),
                            Some(cust),
                        )
                        .await;
                    db.find_customer_by_customer_id_merchant_id(
                        cust,
                        &pi.merchant_id,
                        platform.get_provider().get_key_store(),
                        platform.get_provider().get_account().storage_scheme,
                        use_merchant_reference_id,
                    )
                    .await
                    .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)
                    .ok()
                })
                .await
        })
        .await;

    let payment_attempt = payment_intent
        .as_ref()
        .async_map(|pi| async {
            db.find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                &pi.payment_id,
                &domain::ProcessorMerchantId::from(pi.processor_merchant_id.clone()),
                &pi.active_attempt.get_id(),
                platform.get_processor().get_storage_scheme(),
                platform.get_processor().get_key_store(),
            )
            .await
            .change_context(errors::ApiErrorResponse::PaymentNotFound)
        })
        .await
        .transpose()?;
    let setup_future_usage = payment_intent.as_ref().and_then(|pi| pi.setup_future_usage);
    let is_cit_transaction = payment_attempt
        .as_ref()
        .map(|pa| pa.mandate_details.is_some())
        .unwrap_or(false)
        || setup_future_usage
            .map(|future_usage| future_usage == common_enums::FutureUsage::OffSession)
            .unwrap_or(false);
    let payment_type = payment_attempt.as_ref().map(|pa| {
        let amount = api::Amount::from(pa.net_amount.get_order_amount());
        let mandate_type = if pa.mandate_id.is_some() {
            Some(api::MandateTransactionType::RecurringMandateTransaction)
        } else if is_cit_transaction {
            Some(api::MandateTransactionType::NewMandateTransaction)
        } else {
            None
        };

        helpers::infer_payment_type(amount, mandate_type.as_ref())
    });

    let (_profile_id, business_profile) =
        match payment_intent.as_ref().and_then(|pi| pi.profile_id.clone()) {
            Some(profile_id) => {
                let business_profile = state
                    .accounts_store
                    .find_business_profile_by_profile_id(
                        platform.get_processor().get_key_store(),
                        &profile_id,
                    )
                    .await
                    .to_not_found_response(errors::ApiErrorResponse::ProfileNotFound {
                        id: profile_id.get_string_repr().to_owned(),
                    })?;
                (profile_id, business_profile)
            }
            None => {
                let profile =
                    auth_profile.ok_or(errors::ApiErrorResponse::GenericNotFoundError {
                        message: "Profile id not found".to_string(),
                    })?;
                let profile_id = profile.get_id().clone();
                (profile_id, profile)
            }
        };

    let pms_ctx = Box::pin(build_merchant_enabled_pms_context(
        &state,
        &platform,
        &business_profile,
        payment_intent.as_ref(),
        payment_attempt.as_ref(),
        billing_address.as_ref(),
        shipping_address.as_ref(),
        customer.as_ref(),
        is_cit_transaction,
    ))
    .await?;

    let customer_acceptance_support_config = &state.conf.customer_acceptance_support;

    let mut payment_method_responses: Vec<ResponsePaymentMethodsEnabled> = vec![];
    for key in pms_ctx.payment_experiences_consolidated_hm.iter() {
        let mut payment_method_types = vec![];
        for payment_method_types_hm in key.1 {
            let mut payment_experience_types = vec![];
            for payment_experience_type in payment_method_types_hm.1 {
                payment_experience_types.push(PaymentExperienceTypes {
                    payment_experience_type: *payment_experience_type.0,
                    eligible_connectors: payment_experience_type.1.clone(),
                })
            }

            payment_method_types.push(ResponsePaymentMethodTypes {
                payment_method_type: *payment_method_types_hm.0,
                payment_experience: Some(payment_experience_types),
                card_networks: None,
                bank_names: None,
                bank_debits: None,
                bank_transfers: None,
                // Required fields for PayLater payment method
                required_fields: pms_ctx
                    .required_fields_hm
                    .get(key.0)
                    .and_then(|inner_hm| inner_hm.get(payment_method_types_hm.0))
                    .cloned(),
                surcharge_details: None,
                pm_auth_connector: pms_ctx
                    .pmt_to_auth_connector
                    .get(key.0)
                    .and_then(|pm_map| pm_map.get(payment_method_types_hm.0))
                    .cloned(),
                customer_acceptance_support: customer_acceptance_support_config
                    .get_customer_acceptance_support(*key.0, *payment_method_types_hm.0),
            })
        }

        payment_method_responses.push(ResponsePaymentMethodsEnabled {
            payment_method: *key.0,
            payment_method_types,
        })
    }

    for key in pms_ctx.card_networks_consolidated_hm.iter() {
        let mut payment_method_types = vec![];
        for payment_method_types_hm in key.1 {
            let mut card_network_types = vec![];
            for card_network_type in payment_method_types_hm.1 {
                card_network_types.push(CardNetworkTypes {
                    card_network: card_network_type.0.clone(),
                    eligible_connectors: card_network_type.1.clone(),
                    surcharge_details: None,
                })
            }

            payment_method_types.push(ResponsePaymentMethodTypes {
                payment_method_type: *payment_method_types_hm.0,
                card_networks: Some(card_network_types),
                payment_experience: None,
                bank_names: None,
                bank_debits: None,
                bank_transfers: None,
                // Required fields for Card payment method
                required_fields: pms_ctx
                    .required_fields_hm
                    .get(key.0)
                    .and_then(|inner_hm| inner_hm.get(payment_method_types_hm.0))
                    .cloned(),
                surcharge_details: None,
                pm_auth_connector: pms_ctx
                    .pmt_to_auth_connector
                    .get(key.0)
                    .and_then(|pm_map| pm_map.get(payment_method_types_hm.0))
                    .cloned(),
                customer_acceptance_support: customer_acceptance_support_config
                    .get_customer_acceptance_support(*key.0, *payment_method_types_hm.0),
            })
        }

        payment_method_responses.push(ResponsePaymentMethodsEnabled {
            payment_method: *key.0,
            payment_method_types,
        })
    }

    let mut bank_redirect_payment_method_types = vec![];

    for key in pms_ctx.banks_consolidated_hm.iter() {
        let payment_method_type = *key.0;
        let connectors = key.1.clone();
        let bank_names = get_banks(&state, payment_method_type, connectors)?;
        bank_redirect_payment_method_types.push({
            ResponsePaymentMethodTypes {
                payment_method_type,
                bank_names: Some(bank_names),
                payment_experience: None,
                card_networks: None,
                bank_debits: None,
                bank_transfers: None,
                // Required fields for BankRedirect payment method
                required_fields: pms_ctx
                    .required_fields_hm
                    .get(&api_enums::PaymentMethod::BankRedirect)
                    .and_then(|inner_hm| inner_hm.get(key.0))
                    .cloned(),
                surcharge_details: None,
                pm_auth_connector: pms_ctx
                    .pmt_to_auth_connector
                    .get(&enums::PaymentMethod::BankRedirect)
                    .and_then(|pm_map| pm_map.get(key.0))
                    .cloned(),
                customer_acceptance_support: customer_acceptance_support_config
                    .get_customer_acceptance_support(
                        api_enums::PaymentMethod::BankRedirect,
                        payment_method_type,
                    ),
            }
        })
    }

    if !bank_redirect_payment_method_types.is_empty() {
        payment_method_responses.push(ResponsePaymentMethodsEnabled {
            payment_method: api_enums::PaymentMethod::BankRedirect,
            payment_method_types: bank_redirect_payment_method_types,
        });
    }

    let mut bank_debit_payment_method_types = vec![];

    for key in pms_ctx.bank_debits_consolidated_hm.iter() {
        let payment_method_type = *key.0;
        let connectors = key.1.clone();
        bank_debit_payment_method_types.push({
            ResponsePaymentMethodTypes {
                payment_method_type,
                bank_names: None,
                payment_experience: None,
                card_networks: None,
                bank_debits: Some(api_models::payment_methods::BankDebitTypes {
                    eligible_connectors: connectors.clone(),
                }),
                bank_transfers: None,
                // Required fields for BankDebit payment method
                required_fields: pms_ctx
                    .required_fields_hm
                    .get(&api_enums::PaymentMethod::BankDebit)
                    .and_then(|inner_hm| inner_hm.get(key.0))
                    .cloned(),
                surcharge_details: None,
                pm_auth_connector: pms_ctx
                    .pmt_to_auth_connector
                    .get(&enums::PaymentMethod::BankDebit)
                    .and_then(|pm_map| pm_map.get(key.0))
                    .cloned(),
                customer_acceptance_support: customer_acceptance_support_config
                    .get_customer_acceptance_support(
                        api_enums::PaymentMethod::BankDebit,
                        payment_method_type,
                    ),
            }
        })
    }

    if !bank_debit_payment_method_types.is_empty() {
        payment_method_responses.push(ResponsePaymentMethodsEnabled {
            payment_method: api_enums::PaymentMethod::BankDebit,
            payment_method_types: bank_debit_payment_method_types,
        });
    }

    let mut bank_transfer_payment_method_types = vec![];

    for key in pms_ctx.bank_transfer_consolidated_hm.iter() {
        let payment_method_type = *key.0;
        let connectors = key.1.clone();
        bank_transfer_payment_method_types.push({
            ResponsePaymentMethodTypes {
                payment_method_type,
                bank_names: None,
                payment_experience: None,
                card_networks: None,
                bank_debits: None,
                bank_transfers: Some(api_models::payment_methods::BankTransferTypes {
                    eligible_connectors: connectors,
                }),
                // Required fields for BankTransfer payment method
                required_fields: pms_ctx
                    .required_fields_hm
                    .get(&api_enums::PaymentMethod::BankTransfer)
                    .and_then(|inner_hm| inner_hm.get(key.0))
                    .cloned(),
                surcharge_details: None,
                pm_auth_connector: pms_ctx
                    .pmt_to_auth_connector
                    .get(&enums::PaymentMethod::BankTransfer)
                    .and_then(|pm_map| pm_map.get(key.0))
                    .cloned(),
                customer_acceptance_support: customer_acceptance_support_config
                    .get_customer_acceptance_support(
                        api_enums::PaymentMethod::BankTransfer,
                        payment_method_type,
                    ),
            }
        })
    }

    if !bank_transfer_payment_method_types.is_empty() {
        payment_method_responses.push(ResponsePaymentMethodsEnabled {
            payment_method: api_enums::PaymentMethod::BankTransfer,
            payment_method_types: bank_transfer_payment_method_types,
        });
    }
    let currency = payment_intent.as_ref().and_then(|pi| pi.currency);
    let request_external_three_ds_authentication = payment_intent
        .as_ref()
        .map(|intent| intent.get_request_external_three_ds_authentication())
        .unwrap_or(false);

    let is_guest_customer = payment_intent
        .as_ref()
        .map(|intent| intent.is_guest_customer())
        .unwrap_or(true);

    let merchant_surcharge_configs = if let Some((payment_attempt, payment_intent)) =
        payment_attempt.as_ref().zip(payment_intent.clone())
    {
        Box::pin(call_surcharge_decision_management(
            state,
            &platform,
            &business_profile,
            payment_attempt,
            payment_intent,
            billing_address,
            &mut payment_method_responses,
        ))
        .await?
    } else {
        api_surcharge_decision_configs::MerchantSurchargeConfigs::default()
    };

    let is_tax_connector_enabled = payment_intent
        .as_ref()
        .map(|pi| business_profile.get_is_tax_calculation_enabled(pi))
        .unwrap_or(false);

    let intent_data = payment_intent
        .clone()
        .map(|pi| -> errors::CustomResult<_, errors::ApiErrorResponse> {
            let net_amount = payment_attempt
                .as_ref()
                .map(|pa| pa.net_amount.get_total_amount())
                .unwrap_or(pi.amount);
            let extra = PaymentMethodListIntentDataInput {
                merchant_name: platform
                    .get_processor()
                    .get_account()
                    .merchant_name
                    .as_ref()
                    .map(|n| n.clone().into_inner().peek().clone()),
                mandate_payment: payment_attempt
                    .as_ref()
                    .and_then(|pa| pa.mandate_details.as_ref())
                    .map(|d| d.to_api_mandate_data()),
                payment_type,
                capture_method: payment_attempt.as_ref().and_then(|pa| pa.capture_method),
            };
            pi.into_payment_method_list_intent_data(
                net_amount,
                pms_ctx.connector_supports_installments,
                extra,
                &business_profile,
                customer.as_ref(),
            )
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to build intent data for payment method list")?;

    Ok(services::ApplicationResponse::Json(
        api::PaymentMethodListResponse {
            redirect_url: business_profile.return_url.clone(),
            merchant_name: platform
                .get_processor()
                .get_account()
                .merchant_name
                .to_owned(),
            payment_type,
            payment_methods: payment_method_responses,
            mandate_payment: payment_attempt
                .and_then(|inner| inner.mandate_details)
                .map(|mandate_data_type| mandate_data_type.to_api_mandate_type()),
            show_surcharge_breakup_screen: merchant_surcharge_configs
                .show_surcharge_breakup_screen
                .unwrap_or_default(),
            currency,
            request_external_three_ds_authentication,
            collect_shipping_details_from_wallets: pms_ctx.collect_shipping_details_from_wallets,
            collect_billing_details_from_wallets: pms_ctx.collect_billing_details_from_wallets,
            is_tax_calculation_enabled: is_tax_connector_enabled,
            sdk_next_action: pms_ctx.sdk_next_action,
            is_guest_customer,
            intent_data,
        },
    ))
}

#[cfg(feature = "v1")]
pub fn should_collect_shipping_or_billing_details_from_wallet_connector(
    payment_method: api_enums::PaymentMethod,
    payment_experience_optional: Option<&api_enums::PaymentExperience>,
    business_profile: &Profile,
    mut required_fields_hs: HashMap<String, RequiredFieldInfo>,
) -> HashMap<String, RequiredFieldInfo> {
    match (payment_method, payment_experience_optional) {
        (api_enums::PaymentMethod::Wallet, Some(api_enums::PaymentExperience::InvokeSdkClient))
        | (
            api_enums::PaymentMethod::PayLater,
            Some(api_enums::PaymentExperience::InvokeSdkClient),
        ) => {
            let always_send_billing_details =
                business_profile.always_collect_billing_details_from_wallet_connector;

            let always_send_shipping_details =
                business_profile.always_collect_shipping_details_from_wallet_connector;

            if always_send_billing_details == Some(true) {
                let billing_details = get_billing_required_fields();
                required_fields_hs.extend(billing_details)
            };
            if always_send_shipping_details == Some(true) {
                let shipping_details = get_shipping_required_fields();
                required_fields_hs.extend(shipping_details)
            };

            required_fields_hs
        }
        _ => required_fields_hs,
    }
}

#[cfg(feature = "v1")]
async fn validate_payment_method_and_client_secret(
    cs: &String,
    db: &dyn db::StorageInterface,
    provider: &domain::Provider,
) -> Result<(), error_stack::Report<errors::ApiErrorResponse>> {
    let pm_vec = cs.split("_secret").collect::<Vec<&str>>();
    let pm_id = pm_vec
        .first()
        .ok_or(errors::ApiErrorResponse::MissingRequiredField {
            field_name: "client_secret".into(),
        })?;

    let payment_method = db
        .find_payment_method(
            provider.get_key_store(),
            pm_id,
            provider.get_account().storage_scheme,
        )
        .await
        .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
        .attach_printable("Unable to find payment method")?;

    let client_secret_expired =
        authenticate_pm_client_secret_and_check_expiry(cs, &payment_method)?;
    if client_secret_expired {
        return Err::<(), error_stack::Report<errors::ApiErrorResponse>>(
            (errors::ApiErrorResponse::ClientSecretExpired).into(),
        );
    }
    Ok(())
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn call_surcharge_decision_management(
    state: routes::SessionState,
    platform: &domain::Platform,
    business_profile: &Profile,
    payment_attempt: &storage::PaymentAttempt,
    payment_intent: storage::PaymentIntent,
    billing_address: Option<domain::Address>,
    response_payment_method_types: &mut [ResponsePaymentMethodsEnabled],
) -> errors::RouterResult<api_surcharge_decision_configs::MerchantSurchargeConfigs> {
    if payment_intent.is_settlement_conclusion_applied() {
        return Ok(api_surcharge_decision_configs::MerchantSurchargeConfigs {
            show_surcharge_breakup_screen: Some(false),
        });
    }

    #[cfg(feature = "v1")]
    let algorithm_ref: routing_types::RoutingAlgorithmRef = platform
        .get_processor()
        .get_account()
        .routing_algorithm
        .clone()
        .map(|val| val.parse_value("routing algorithm"))
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Could not decode the routing algorithm")?
        .unwrap_or_default();

    // TODO: Move to business profile surcharge decision column
    #[cfg(feature = "v2")]
    let algorithm_ref: routing_types::RoutingAlgorithmRef = todo!();

    let (surcharge_results, merchant_sucharge_configs) = Box::pin(
        perform_surcharge_decision_management_for_payment_method_list(
            &state,
            algorithm_ref,
            payment_attempt,
            &payment_intent,
            billing_address.as_ref().map(Into::into),
            response_payment_method_types,
        ),
    )
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("error performing surcharge decision operation")?;
    if !surcharge_results.is_empty_result() {
        surcharge_results
            .persist_individual_surcharge_details_in_redis(&state, business_profile)
            .await?;
        let _ = state
            .store
            .update_payment_intent(
                payment_intent,
                storage::PaymentIntentUpdate::SurchargeApplicableUpdate {
                    surcharge_applicable: true,
                    updated_by: platform
                        .get_processor()
                        .get_account()
                        .storage_scheme
                        .to_string(),
                },
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
            .attach_printable("Failed to update surcharge_applicable in Payment Intent");
    }
    Ok(merchant_sucharge_configs)
}

#[cfg(feature = "v1")]
pub async fn call_surcharge_decision_management_for_saved_card(
    state: &routes::SessionState,
    platform: &domain::Platform,
    business_profile: &Profile,
    payment_attempt: &storage::PaymentAttempt,
    payment_intent: storage::PaymentIntent,
    customer_payment_method_response: &mut api::CustomerPaymentMethodsListResponse,
) -> errors::RouterResult<()> {
    if payment_intent.is_settlement_conclusion_applied() {
        return Ok(());
    }

    #[cfg(feature = "v1")]
    let algorithm_ref: routing_types::RoutingAlgorithmRef = platform
        .get_processor()
        .get_account()
        .routing_algorithm
        .clone()
        .map(|val| val.parse_value("routing algorithm"))
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Could not decode the routing algorithm")?
        .unwrap_or_default();
    #[cfg(feature = "v2")]
    let algorithm_ref: routing_types::RoutingAlgorithmRef = todo!();

    // TODO: Move to business profile surcharge column
    let surcharge_results = Box::pin(perform_surcharge_decision_management_for_saved_cards(
        state,
        algorithm_ref,
        payment_attempt,
        &payment_intent,
        &mut customer_payment_method_response.customer_payment_methods,
    ))
    .await
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("error performing surcharge decision operation")?;
    if !surcharge_results.is_empty_result() {
        surcharge_results
            .persist_individual_surcharge_details_in_redis(state, business_profile)
            .await?;
        let _ = state
            .store
            .update_payment_intent(
                payment_intent,
                storage::PaymentIntentUpdate::SurchargeApplicableUpdate {
                    surcharge_applicable: true,
                    updated_by: platform
                        .get_processor()
                        .get_account()
                        .storage_scheme
                        .to_string(),
                },
                platform.get_processor().get_key_store(),
                platform.get_processor().get_storage_scheme(),
            )
            .await
            .to_not_found_response(errors::ApiErrorResponse::PaymentNotFound)
            .attach_printable("Failed to update surcharge_applicable in Payment Intent");
    }
    Ok(())
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn filter_payment_methods(
    graph: &cgraph::ConstraintGraph<dir::DirValue>,
    mca_id: id_type::MerchantConnectorAccountId,
    payment_methods: &[Secret<serde_json::Value>],
    req: &mut api::PaymentMethodListRequest,
    resp: &mut Vec<ResponsePaymentMethodIntermediate>,
    payment_intent: Option<&storage::PaymentIntent>,
    payment_attempt: Option<&storage::PaymentAttempt>,
    address: Option<&domain::Address>,
    connector: String,
    configs: &settings::Settings<RawSecret>,
    auto_fallback_capture_method: Option<common_enums::AutoFallbackCaptureMethod>,
) -> errors::CustomResult<(), errors::ApiErrorResponse> {
    for payment_method in payment_methods.iter() {
        let parse_result = serde_json::from_value::<PaymentMethodsEnabled>(
            payment_method.clone().expose().clone(),
        );
        if let Ok(payment_methods_enabled) = parse_result {
            let payment_method = payment_methods_enabled.payment_method;

            let allowed_payment_method_types = payment_intent.and_then(|payment_intent| {
                payment_intent
                    .allowed_payment_method_types
                    .clone()
                    .map(|val| val.parse_value("Vec<PaymentMethodType>"))
                    .transpose()
                    .unwrap_or_else(|error| {
                        logger::error!(
                            ?error,
                            "Failed to deserialize PaymentIntent allowed_payment_method_types"
                        );
                        None
                    })
            });

            for payment_method_type_info in payment_methods_enabled
                .payment_method_types
                .unwrap_or_default()
            {
                if filter_recurring_based(&payment_method_type_info, req.recurring_enabled)
                    && filter_installment_based(
                        &payment_method_type_info,
                        req.installment_payment_enabled,
                    )
                    && filter_amount_based(&payment_method_type_info, req.amount)
                {
                    let payment_method_object = payment_method_type_info.clone();

                    let pm_dir_value: dir::DirValue =
                        (payment_method_type_info.payment_method_type, payment_method)
                            .into_dir_value()
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("pm_value_node not created")?;

                    let connector_variant = api_enums::Connector::from_str(connector.as_str())
                        .change_context(errors::ConnectorError::InvalidConnectorName)
                        .change_context(errors::ApiErrorResponse::InvalidDataValue {
                            field_name: "connector".into(),
                        })
                        .attach_printable_lazy(|| {
                            format!("unable to parse connector name {connector:?}")
                        })?;

                    let mut context_values: Vec<dir::DirValue> = Vec::new();
                    context_values.push(pm_dir_value.clone());

                    payment_intent.map(|intent| {
                        intent.currency.map(|currency| {
                            context_values.push(dir::DirValue::PaymentCurrency(currency))
                        })
                    });
                    address.map(|address| {
                        address.country.map(|country| {
                            context_values.push(dir::DirValue::BillingCountry(
                                common_enums::Country::from_alpha2(country),
                            ))
                        })
                    });

                    // Addition of Connector to context
                    if let Ok(connector) = api_enums::RoutableConnectors::from_str(
                        connector_variant.to_string().as_str(),
                    ) {
                        context_values.push(dir::DirValue::Connector(Box::new(
                            api_models::routing::ast::ConnectorChoice { connector },
                        )));
                    };

                    let filter_pm_based_on_allowed_types = filter_pm_based_on_allowed_types(
                        allowed_payment_method_types.as_ref(),
                        payment_method_object.payment_method_type,
                    );

                    // Filter logic for payment method types based on the below conditions
                    // Case 1: If the payment method type support Zero Mandate flow, filter only payment method type that support it
                    // Case 2: Whether the payment method type support Mandates or not, list all the payment method types
                    if payment_attempt
                        .and_then(|attempt| attempt.mandate_details.as_ref())
                        .is_some()
                        || payment_intent
                            .and_then(|intent| intent.setup_future_usage)
                            .map(|future_usage| {
                                future_usage == common_enums::FutureUsage::OffSession
                            })
                            .unwrap_or(false)
                    {
                        payment_intent.map(|intent| intent.amount).map(|amount| {
                            if amount == MinorUnit::zero() {
                                if configs
                                    .zero_mandates
                                    .supported_payment_methods
                                    .0
                                    .get(&payment_method)
                                    .and_then(|supported_pm_for_mandates| {
                                        supported_pm_for_mandates
                                            .0
                                            .get(&payment_method_type_info.payment_method_type)
                                            .map(|supported_connector_for_mandates| {
                                                supported_connector_for_mandates
                                                    .connector_list
                                                    .contains(&connector_variant)
                                            })
                                    })
                                    .unwrap_or(false)
                                {
                                    context_values.push(dir::DirValue::PaymentType(
                                        euclid::enums::PaymentType::SetupMandate,
                                    ));
                                }
                            } else if configs
                                .mandates
                                .supported_payment_methods
                                .0
                                .get(&payment_method)
                                .and_then(|supported_pm_for_mandates| {
                                    supported_pm_for_mandates
                                        .0
                                        .get(&payment_method_type_info.payment_method_type)
                                        .map(|supported_connector_for_mandates| {
                                            supported_connector_for_mandates
                                                .connector_list
                                                .contains(&connector_variant)
                                        })
                                })
                                .unwrap_or(false)
                            {
                                context_values.push(dir::DirValue::PaymentType(
                                    euclid::enums::PaymentType::NewMandate,
                                ));
                            } else {
                                context_values.push(dir::DirValue::PaymentType(
                                    euclid::enums::PaymentType::NonMandate,
                                ));
                            }
                        });
                    } else {
                        context_values.push(dir::DirValue::PaymentType(
                            euclid::enums::PaymentType::NonMandate,
                        ));
                    }

                    payment_attempt
                        .and_then(|attempt| attempt.mandate_data.as_ref())
                        .map(|mandate_detail| {
                            if mandate_detail.update_mandate_id.is_some() {
                                context_values.push(dir::DirValue::PaymentType(
                                    euclid::enums::PaymentType::UpdateMandate,
                                ));
                            }
                        });

                    // With auto_fallback_capture_method enabled an unsupported capture method is
                    // replaced by automatic at confirm, so it must not hide payment methods here.
                    // A payment already requesting automatic capture has no fallback and is
                    // still filtered.
                    payment_attempt
                        .and_then(|inner| inner.capture_method)
                        .filter(|&capture_method| {
                            !auto_fallback_capture_method
                                .is_some_and(|setting| setting.can_fall_back_from(capture_method))
                        })
                        .map(|capture_method| {
                            context_values.push(dir::DirValue::CaptureMethod(capture_method));
                        });

                    let filter_pm_card_network_based = filter_pm_card_network_based(
                        payment_method_object.card_networks.as_ref(),
                        req.card_networks.as_ref(),
                        payment_method_object.payment_method_type,
                    );

                    let saved_payment_methods_filter = req
                        .client_secret
                        .as_ref()
                        .map(|cs| {
                            if cs.starts_with("pm_") {
                                configs
                                    .saved_payment_methods
                                    .sdk_eligible_payment_methods
                                    .contains(payment_method.to_string().as_str())
                            } else {
                                true
                            }
                        })
                        .unwrap_or(true);

                    let context = AnalysisContext::from_dir_values(context_values.clone());
                    logger::info!("Context created for List Payment method is {:?}", context);

                    let domain_ident: &[String] = &[mca_id.clone().get_string_repr().to_string()];
                    let result = graph.key_value_analysis(
                        pm_dir_value.clone(),
                        &context,
                        &mut cgraph::Memoization::new(),
                        &mut cgraph::CycleCheck::new(),
                        Some(domain_ident),
                    );
                    if let Err(ref e) = result {
                        logger::error!(
                            "Error while performing Constraint graph's key value analysis
                            for list payment methods {:?}",
                            e
                        );
                    } else if filter_pm_based_on_allowed_types
                        && filter_pm_card_network_based
                        && saved_payment_methods_filter
                        && matches!(result, Ok(()))
                    {
                        let response_pm_type = ResponsePaymentMethodIntermediate::new(
                            payment_method_object,
                            connector.clone(),
                            mca_id.get_string_repr().to_string(),
                            payment_method,
                        );
                        resp.push(response_pm_type);
                    } else {
                        logger::error!("Filtering Payment Methods Failed");
                    }
                }
            }
        }
    }
    Ok(())
}

fn filter_amount_based(
    payment_method: &RequestPaymentMethodTypes,
    amount: Option<MinorUnit>,
) -> bool {
    let min_check = amount
        .and_then(|amt| payment_method.minimum_amount.map(|min_amt| amt >= min_amt))
        .unwrap_or(true);
    let max_check = amount
        .and_then(|amt| payment_method.maximum_amount.map(|max_amt| amt <= max_amt))
        .unwrap_or(true);
    (min_check && max_check) || amount == Some(MinorUnit::zero())
}

fn filter_installment_based(
    payment_method: &RequestPaymentMethodTypes,
    installment_payment_enabled: Option<bool>,
) -> bool {
    installment_payment_enabled
        .is_none_or(|enabled| payment_method.installment_payment_enabled == Some(enabled))
}

fn filter_pm_card_network_based(
    pm_card_networks: Option<&Vec<api_enums::CardNetwork>>,
    request_card_networks: Option<&Vec<api_enums::CardNetwork>>,
    pm_type: api_enums::PaymentMethodType,
) -> bool {
    match pm_type {
        api_enums::PaymentMethodType::Credit | api_enums::PaymentMethodType::Debit => {
            match (pm_card_networks, request_card_networks) {
                (Some(pm_card_networks), Some(request_card_networks)) => request_card_networks
                    .iter()
                    .all(|card_network| pm_card_networks.contains(card_network)),
                (None, Some(_)) => false,
                _ => true,
            }
        }
        _ => true,
    }
}

fn filter_pm_based_on_allowed_types(
    allowed_types: Option<&Vec<api_enums::PaymentMethodType>>,
    payment_method_type: api_enums::PaymentMethodType,
) -> bool {
    allowed_types.is_none_or(|pm| pm.contains(&payment_method_type))
}

fn filter_recurring_based(
    payment_method: &RequestPaymentMethodTypes,
    recurring_enabled: Option<bool>,
) -> bool {
    recurring_enabled.is_none_or(|enabled| payment_method.recurring_enabled == Some(enabled))
}

#[cfg(feature = "v1")]
pub async fn do_set_default_payment_method(
    state: routes::SessionState,
    platform: domain::Platform,
    client_secret: Option<String>,
    customer_id: &id_type::CustomerId,
    payment_method_id: String,
) -> errors::RouterResponse<api_models::payment_methods::CustomerDefaultPaymentMethodResponse> {
    let payment_intent =
        helpers::verify_payment_intent_time_and_client_secret(&state, &platform, client_secret)
            .await?;

    // A client secret proves access only to its own payment's customer. The path can hold the
    // customer's `merchant_reference_id` while the payment holds the customer record id, so
    // resolve it first; calls without a client secret skip the lookup.
    let is_other_customer = match &payment_intent {
        Some(intent) => {
            let resolved_customer_id =
                helpers::resolve_request_customer_id(&state, platform.get_provider(), customer_id)
                    .await;
            intent.customer_id.as_ref() != Some(&resolved_customer_id)
        }
        None => false,
    };
    utils::when(is_other_customer, || {
        Err(errors::ApiErrorResponse::Unauthorized)
    })
    .attach_printable("Customer ID does not match payment intent")?;

    PmCards {
        state: &state,
        provider: platform.get_provider(),
    }
    .set_default_payment_method(
        platform.get_provider().get_account().get_id(),
        customer_id,
        payment_method_id,
        platform.get_initiator(),
    )
    .await
}

#[cfg(feature = "v1")]
pub async fn do_list_customer_pm_fetch_customer_if_not_passed(
    state: routes::SessionState,
    platform: domain::Platform,
    req: Option<api::PaymentMethodListRequest>,
    customer_id: Option<&id_type::CustomerId>,
) -> errors::RouterResponse<api::CustomerPaymentMethodsListResponse> {
    let dimensions = dimension_state::Dimensions::new()
        .with_processor_merchant_id(platform.get_processor().get_processor_merchant_id())
        .with_provider_merchant_id(platform.get_provider().get_provider_merchant_id());
    let limit = req.as_ref().and_then(|pml_req| pml_req.limit);
    let cloned_secret = req.and_then(|r| r.client_secret);

    let payment_intent: Option<hyperswitch_domain_models::payments::PaymentIntent> =
        helpers::verify_payment_intent_time_and_client_secret(&state, &platform, cloned_secret)
            .await?;

    if let Some(customer_id) = customer_id {
        // A client secret proves access only to its own payment's customer. The path can hold the
        // customer's `merchant_reference_id` while the payment holds the customer record id, so
        // resolve it first; calls without a client secret skip the lookup.
        let is_other_customer = match &payment_intent {
            Some(intent) => {
                let resolved_customer_id = helpers::resolve_request_customer_id(
                    &state,
                    platform.get_provider(),
                    customer_id,
                )
                .await;
                intent.customer_id.as_ref() != Some(&resolved_customer_id)
            }
            None => false,
        };
        utils::when(is_other_customer, || {
            Err(errors::ApiErrorResponse::Unauthorized)
        })
        .attach_printable("Customer ID does not match payment intent")?;
        Box::pin(list_customer_payment_method(
            &state,
            &platform,
            None,
            None,
            customer_id,
            limit,
            &dimensions,
        ))
        .await
    } else {
        if let Some(payment_link_id) = payment_intent
            .as_ref()
            .and_then(|intent| intent.payment_link_id.as_ref())
        {
            let payment_link = state
                .store
                .find_payment_link_by_payment_link_id(payment_link_id)
                .await
                .to_not_found_response(errors::ApiErrorResponse::PaymentLinkNotFound)?;

            // Require a configured secure link before exposing saved payment methods.
            // Public and secure URLs still share the same payment client secret.
            utils::when(payment_link.secure_link.is_none(), || {
                Err(errors::ApiErrorResponse::AccessForbidden {
                    resource: router_env::Flow::CustomerPaymentMethodsList.to_string(),
                })
            })
            .attach_printable("Saved payment methods are unavailable for open payment links")?;
        }

        let payment_attempt = payment_intent
            .as_ref()
            .async_map(|payment_intent| async {
                state
                    .store
                    .find_payment_attempt_by_payment_id_processor_merchant_id_attempt_id(
                        &payment_intent.payment_id,
                        &domain::ProcessorMerchantId::from(
                            payment_intent.processor_merchant_id.clone(),
                        ),
                        &payment_intent.active_attempt.get_id(),
                        platform.get_processor().get_storage_scheme(),
                        platform.get_processor().get_key_store(),
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::PaymentNotFound)
            })
            .await
            .transpose()?;

        match payment_intent
            .as_ref()
            .and_then(|intent| intent.customer_id.to_owned())
        {
            Some(customer_id) => {
                Box::pin(list_customer_payment_method(
                    &state,
                    &platform,
                    payment_intent.as_ref(),
                    payment_attempt.as_ref(),
                    &customer_id,
                    limit,
                    &dimensions,
                ))
                .await
            }
            None => {
                let response = api::CustomerPaymentMethodsListResponse {
                    customer_payment_methods: Vec::new(),
                    is_guest_customer: Some(true),
                };
                Ok(services::ApplicationResponse::Json(response))
            }
        }
    }
}

/// Returns saved wallet display details for PayPal, the currently supported wallet subtype.
/// Other wallet subtypes and non-wallet payment method data return no display details.
#[cfg(feature = "v1")]
fn get_saved_wallet_details_for_client(
    pm: &domain::PaymentMethod,
) -> errors::RouterResult<Option<WalletPaymentMethodDataForClient>> {
    let payment_method_data = pm
        .payment_method_data
        .as_ref()
        .map(|data| {
            data.get_inner()
                .peek()
                .clone()
                .parse_value::<domain::PaymentMethodsData>("PaymentMethodsData")
        })
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to parse saved wallet data")?;

    Ok(match payment_method_data {
        Some(domain::PaymentMethodsData::WalletDetails(info))
            if pm.get_payment_method_subtype() == Some(enums::PaymentMethodType::Paypal) =>
        {
            Some(WalletPaymentMethodDataForClient::PayPal(Box::new(
                info.into(),
            )))
        }
        Some(domain::PaymentMethodsData::WalletDetails(..))
        | Some(domain::PaymentMethodsData::Card(..))
        | Some(domain::PaymentMethodsData::BankDetails(..))
        | Some(domain::PaymentMethodsData::NetworkToken(..))
        | Some(domain::PaymentMethodsData::BankDebit(..))
        | Some(domain::PaymentMethodsData::BankRedirect(..))
        | None => None,
    })
}

#[cfg(feature = "v1")]
type CardAccounts =
    HashMap<enums::PaymentMethodType, Vec<(id_type::MerchantConnectorAccountId, bool)>>;

/// Routing can select any eligible account. Each must have an active token for this card.
#[cfg(feature = "v1")]
pub(super) fn processor_token_payment_id<'a>(
    intent: Option<&'a storage::PaymentIntent>,
    accounts: &CardAccounts,
    method: enums::PaymentMethod,
    subtype: Option<enums::PaymentMethodType>,
    has_token: impl Fn(&id_type::MerchantConnectorAccountId) -> bool,
) -> Option<&'a id_type::PaymentId> {
    if method != enums::PaymentMethod::Card {
        return None;
    }
    let candidates = accounts.get(&subtype?).filter(|ids| !ids.is_empty())?;
    candidates
        .iter()
        .all(|(id, supported)| *supported && has_token(id))
        .then_some(&intent?.payment_id)
}

#[cfg(feature = "v1")]
pub(super) async fn cvvless_card_accounts(
    state: &routes::SessionState,
    intent: Option<&storage::PaymentIntent>,
    attempt: Option<&storage::PaymentAttempt>,
    accounts: Option<&domain::MerchantConnectorAccountsWithoutEncrypted>,
) -> errors::RouterResult<CardAccounts> {
    let (Some(intent), Some(attempt), Some(accounts)) = (intent, attempt, accounts) else {
        return Ok(HashMap::new());
    };
    let Some(profile_id) = intent.profile_id.as_ref() else {
        return Ok(HashMap::new());
    };
    if intent.setup_future_usage.is_some()
        || intent.off_session == Some(true)
        || attempt.mandate_details.is_some()
        || attempt.authentication_type == Some(enums::AuthenticationType::ThreeDs)
    {
        return Ok(HashMap::new());
    }
    let route = attempt
        .straight_through_algorithm
        .clone()
        .and_then(|value| {
            value
                .parse_value::<storage::PaymentRoutingInfo>("PaymentRoutingInfo")
                .ok()
        })
        .and_then(|info| match info.algorithm {
            Some(api_models::routing::StraightThroughAlgorithm::Single(choice)) => Some(choice),
            _ => None,
        });
    let candidates = accounts
        .iter()
        .filter(|mca| {
            mca.connector_type == ConnectorType::PaymentProcessor
                && mca.status == common_enums::ConnectorStatus::Active
                && mca.disabled != Some(true)
                && attempt
                    .merchant_connector_id
                    .as_ref()
                    .is_none_or(|id| id == &mca.merchant_connector_id)
                && attempt
                    .connector
                    .as_ref()
                    .is_none_or(|name| name == &mca.connector_name)
                && route.as_ref().is_none_or(|choice| {
                    choice.connector.to_string() == mca.connector_name
                        && choice
                            .merchant_connector_id
                            .as_ref()
                            .is_none_or(|id| id == &mca.merchant_connector_id)
                })
        })
        .filter_map(|mca| {
            let methods = mca.payment_methods_enabled.as_ref()?;
            let supported = api::ConnectorData::convert_connector(&mca.connector_name)
                .is_ok_and(|connector| connector.supports_processor_token_cit_without_cvv());
            Some((mca, methods, supported))
        })
        .collect::<Vec<_>>();
    if !candidates.iter().any(|(_, _, supported)| *supported) {
        return Ok(HashMap::new());
    }

    let graph =
        payment_method_filter_graph(state, &intent.processor_merchant_id, profile_id, accounts)
            .await?;
    let mut eligible = CardAccounts::new();
    for (mca, methods, supported) in candidates {
        let mut response = Vec::new();
        filter_payment_methods(
            &graph,
            mca.get_id(),
            methods,
            &mut api::PaymentMethodListRequest {
                amount: Some(intent.amount),
                ..Default::default()
            },
            &mut response,
            Some(intent),
            Some(attempt),
            None,
            mca.connector_name.clone(),
            &state.conf,
            None,
        )
        .await?;
        for card in response
            .into_iter()
            .filter(|pm| pm.payment_method == enums::PaymentMethod::Card)
        {
            eligible
                .entry(card.payment_method_type)
                .or_default()
                .push((mca.get_id(), supported));
        }
    }
    Ok(eligible)
}

#[cfg(feature = "v1")]
pub async fn list_customer_payment_method(
    state: &routes::SessionState,
    platform: &domain::Platform,
    payment_intent: Option<&storage::PaymentIntent>,
    payment_attempt: Option<&storage::PaymentAttempt>,
    customer_id: &id_type::CustomerId,
    limit: Option<i64>,
    dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantId,
) -> errors::RouterResponse<api::CustomerPaymentMethodsListResponse> {
    let db = &*state.store;
    let off_session_payment_flag = payment_intent
        .as_ref()
        .map(|pi| {
            matches!(
                pi.setup_future_usage,
                Some(common_enums::FutureUsage::OffSession)
            )
        })
        .unwrap_or(false);

    let use_merchant_reference_id =
        payments_helpers::should_use_merchant_reference_id_as_customer_id_for_provider(
            state,
            platform.get_provider(),
            Some(customer_id),
        )
        .await;
    let customer = db
        .find_customer_by_customer_id_merchant_id(
            customer_id,
            platform.get_provider().get_account().get_id(),
            platform.get_provider().get_key_store(),
            platform.get_provider().get_account().storage_scheme,
            use_merchant_reference_id,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::CustomerNotFound)?;

    // Get requires_cvv using type-safe dimensions config
    let requires_cvv = dimensions
        .get_requires_cvv(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            Some(customer_id),
        )
        .await;

    let resp = db
        .find_payment_method_by_customer_id_merchant_id_status(
            platform.get_provider().get_key_store(),
            customer_id,
            platform.get_provider().get_account().get_id(),
            common_enums::PaymentMethodStatus::Active,
            limit,
            platform.get_provider().get_account().storage_scheme,
        )
        .await
        .to_not_found_response(errors::ApiErrorResponse::PaymentMethodNotFound)?;
    let mut customer_pms = Vec::new();

    let profile_id = payment_intent
        .as_ref()
        .map(|payment_intent| {
            payment_intent
                .profile_id
                .clone()
                .get_required_value("profile_id")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("profile_id is not set in payment_intent")
        })
        .transpose()?;

    let business_profile = core_utils::validate_and_get_business_profile(
        state.accounts_store.as_ref(),
        platform.get_processor(),
        profile_id.as_ref(),
    )
    .await?;

    let is_connector_agnostic_mit_enabled = business_profile
        .as_ref()
        .and_then(|business_profile| business_profile.is_connector_agnostic_mit_enabled)
        .unwrap_or(false);

    // The MCA list is used to evaluate if the payment method has connector_mandate_details for any active MCA
    let merchant_connector_accounts = match business_profile.as_ref() {
        Some(business_profile) => Some(
            state.accounts_store.list_enabled_merchant_connector_accounts_without_encrypted_by_merchant_id_profile_id(
                        platform.get_processor().get_account().get_id(),
                        business_profile.get_id(),
                    )
                .await
                .change_context(
                    errors::ApiErrorResponse::MerchantConnectorAccountNotFound {
                        id: platform
                            .get_processor()
                            .get_account()
                            .get_id()
                            .get_string_repr()
                            .to_owned(),
                    },
                )?,
        ),
        None => None,
    };

    let has_saved_card = resp.iter().any(|pm| {
        pm.get_payment_method_type() == Some(enums::PaymentMethod::Card)
            && pm.get_payment_method_subtype().is_some()
            && pm.connector_mandate_details.is_some()
    });
    let cvvless_accounts = cvvless_card_accounts(
        state,
        payment_intent,
        payment_attempt,
        merchant_connector_accounts
            .as_ref()
            .filter(|_| has_saved_card),
    )
    .await?;
    let pre_routing_results = payment_attempt
        .as_ref()
        .and_then(|pa| pa.straight_through_algorithm.clone())
        .and_then(|val| {
            val.parse_value::<storage::PaymentRoutingInfo>("PaymentRoutingInfo")
                .ok()
        })
        .and_then(|routing_info| routing_info.pre_routing_results);

    for pm in resp.into_iter() {
        if pm
            .get_payment_method_subtype()
            .is_some_and(|payment_method_type| !payment_method_type.is_customer_selectable())
        {
            continue;
        }

        let parent_payment_method_token = generate_id(consts::ID_LENGTH, "token");

        let payment_method = pm
            .get_payment_method_type()
            .get_required_value("payment_method")?;

        let pm_list_context = get_pm_list_context(
            state,
            &payment_method,
            platform.get_provider().get_key_store(),
            &pm,
            Some(parent_payment_method_token.clone()),
            true,
            false,
            platform.get_provider(),
            profile_id.as_ref(),
            merchant_connector_accounts.as_ref(),
            pre_routing_results.as_ref(),
        )
        .await?;

        if pm_list_context.is_none() {
            continue;
        }

        let pm_list_context = pm_list_context.get_required_value("PaymentMethodListContext")?;

        // Retrieve the masked bank details to be sent as a response
        let bank_details = if matches!(
            payment_method,
            enums::PaymentMethod::BankDebit | enums::PaymentMethod::BankRedirect
        ) {
            get_masked_bank_details(&pm).await.unwrap_or_else(|error| {
                logger::error!(?error);
                None
            })
        } else {
            None
        };

        let payment_method_billing = pm
            .payment_method_billing_address
            .clone()
            .map(|decrypted_data| decrypted_data.into_inner().expose())
            .map(|decrypted_value| decrypted_value.parse_value("payment method billing address"))
            .transpose()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("unable to decrypt payment method billing address details")?;
        let connector_mandate_details = pm
            .get_common_mandate_reference()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to deserialize to Payment Mandate Reference ")?;
        let processor_token_payment_id = processor_token_payment_id(
            payment_intent,
            &cvvless_accounts,
            payment_method,
            pm.get_payment_method_subtype(),
            |id| {
                connector_mandate_details
                    .payments
                    .as_ref()
                    .and_then(|tokens| tokens.active_for_account(id))
                    .is_some()
            },
        );
        let mca_enabled = get_mca_status(
            is_connector_agnostic_mit_enabled,
            Some(connector_mandate_details),
            pm.network_transaction_id.as_ref(),
            merchant_connector_accounts.as_ref(),
        )
        .await?;

        let requires_cvv = if is_connector_agnostic_mit_enabled {
            requires_cvv
                && !(off_session_payment_flag
                    && (pm.connector_mandate_details.is_some()
                        || pm.network_transaction_id.is_some()))
        } else {
            requires_cvv && !(off_session_payment_flag && pm.connector_mandate_details.is_some())
        };
        let requires_cvv = requires_cvv && processor_token_payment_id.is_none();
        let pma = api::CustomerPaymentMethod {
            wallets: get_saved_wallet_details_for_client(&pm)?,
            payment_token: parent_payment_method_token.to_owned(),
            payment_method_id: pm.payment_method_id.clone(),
            customer_id: pm.customer_id.clone().get_required_value("customer_id")?,
            payment_method,
            payment_method_type: pm.get_payment_method_subtype(),
            payment_method_issuer: pm.payment_method_issuer,
            card: pm_list_context.card_details,
            metadata: pm.metadata,
            payment_method_issuer_code: pm.payment_method_issuer_code,
            recurring_enabled: Some(mca_enabled),
            installment_payment_enabled: Some(false),
            payment_experience: Some(vec![api_models::enums::PaymentExperience::RedirectToUrl]),
            created: Some(pm.created_at),
            #[cfg(feature = "payouts")]
            bank_transfer: pm_list_context
                .bank_transfer_details
                .map(|details| details.into()),
            bank: bank_details,
            surcharge_details: None,
            requires_cvv,
            last_used_at: Some(pm.last_used_at),
            default_payment_method_set: customer.default_payment_method_id.is_some()
                && customer.default_payment_method_id == Some(pm.payment_method_id),
            billing: payment_method_billing,
        };
        if requires_cvv || mca_enabled {
            customer_pms.push(pma.to_owned());
        }

        let redis_conn = state
            .store
            .get_redis_conn()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get redis connection")?;

        let intent_fulfillment_time = business_profile
            .as_ref()
            .and_then(|b_profile| b_profile.get_order_fulfillment_time())
            .unwrap_or(consts::DEFAULT_INTENT_FULFILLMENT_TIME);

        let hyperswitch_token_data = pm_list_context
            .hyperswitch_token_data
            .get_required_value("PaymentTokenData")?
            .with_processor_token_cit(processor_token_payment_id);

        ParentPaymentMethodToken::create_key_for_token((
            &parent_payment_method_token,
            pma.payment_method,
        ))
        .insert(intent_fulfillment_time, hyperswitch_token_data, state)
        .await?;

        if let Some(metadata) = pma.metadata {
            let pm_metadata_vec: payment_methods::PaymentMethodMetadata = metadata
                .parse_value("PaymentMethodMetadata")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable(
                    "Failed to deserialize metadata to PaymentmethodMetadata struct",
                )?;

            for pm_metadata in pm_metadata_vec.payment_method_tokenization {
                let key = format!(
                    "pm_token_{}_{}_{}",
                    parent_payment_method_token, pma.payment_method, pm_metadata.0
                );

                redis_conn
                    .set_key_with_expiry(&key.into(), pm_metadata.1, intent_fulfillment_time)
                    .await
                    .change_context(errors::StorageError::KVError)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to add data in redis")?;
            }
        }
    }

    // // Filter to keep only the latest Apple Pay method if duplicates exist
    let filtered_customer_pms =
        domain::PaymentMethod::filter_latest_wallet_methods(customer_pms, |pm| {
            (pm.payment_method, pm.payment_method_type, pm.last_used_at)
        });

    let mut response = api::CustomerPaymentMethodsListResponse {
        customer_payment_methods: filtered_customer_pms,
        is_guest_customer: payment_intent.as_ref().map(|_| false), //to return this key only when the request is tied to a payment intent
    };

    Box::pin(perform_surcharge_ops(
        payment_intent,
        payment_attempt,
        state,
        platform,
        business_profile,
        &mut response,
    ))
    .await?;

    Ok(services::ApplicationResponse::Json(response))
}

#[cfg(feature = "v1")]
#[allow(clippy::too_many_arguments)]
pub async fn get_pm_list_context(
    state: &routes::SessionState,
    payment_method: &enums::PaymentMethod,
    #[cfg(feature = "payouts")] key_store: &domain::MerchantKeyStore,
    #[cfg(not(feature = "payouts"))] _key_store: &domain::MerchantKeyStore,
    pm: &domain::PaymentMethod,
    #[cfg(feature = "payouts")] parent_payment_method_token: Option<String>,
    #[cfg(not(feature = "payouts"))] _parent_payment_method_token: Option<String>,
    is_payment_associated: bool,
    force_fetch_pm_from_vault: bool,
    provider: &domain::Provider,
    // The three params below are only used for the BankRedirect arm; all other callers
    // (e.g. the payouts validator) can pass `None` for each.
    bank_redirect_profile_id: Option<&id_type::ProfileId>,
    bank_redirect_mcas: Option<&domain::MerchantConnectorAccountsWithoutEncrypted>,
    bank_redirect_pre_routing: Option<
        &HashMap<api_enums::PaymentMethodType, storage::PreRoutingConnectorChoice>,
    >,
) -> Result<Option<PaymentMethodListContext>, error_stack::Report<errors::ApiErrorResponse>> {
    let cards = PmCards { state, provider };
    let payment_method_retrieval_context = match payment_method {
        enums::PaymentMethod::Card => {
            let card_details = if force_fetch_pm_from_vault {
                Some(cards.get_card_details_from_locker(pm).await?)
            } else {
                cards.get_card_details_with_locker_fallback(pm).await?
            };

            card_details.as_ref().map(|card| PaymentMethodListContext {
                card_details: Some(card.clone()),
                #[cfg(feature = "payouts")]
                bank_transfer_details: None,
                #[cfg(feature = "payouts")]
                wallet_details: None,
                hyperswitch_token_data: is_payment_associated.then_some(
                    PaymentTokenData::permanent_card(
                        Some(pm.get_id().clone()),
                        pm.locker_id.clone().or(Some(pm.get_id().clone())),
                        pm.locker_id.clone().unwrap_or(pm.get_id().clone()),
                        pm.network_token_requestor_reference_id
                            .clone()
                            .or(Some(pm.get_id().clone())),
                    ),
                ),
            })
        }

        enums::PaymentMethod::BankDebit => {
            get_pm_list_context_for_bank_debit(pm, is_payment_associated)
                .await
                .unwrap_or_else(|err| {
                    logger::error!(error=?err);
                    None
                })
        }

        enums::PaymentMethod::BankRedirect => get_pm_list_context_for_bank_redirect(
            pm,
            is_payment_associated,
            bank_redirect_profile_id,
            bank_redirect_mcas,
            bank_redirect_pre_routing,
        )
        .await
        .inspect_err(|err| {
            logger::error!(error = ?err);
        })
        .unwrap_or(None),

        enums::PaymentMethod::Wallet => {
            #[cfg(feature = "payouts")]
            let wallet_details = if force_fetch_pm_from_vault {
                Some(
                    get_wallet_from_hs_locker(
                        state,
                        provider,
                        &pm.customer_id.clone().get_required_value("customer_id")?,
                        pm.locker_id.as_ref().unwrap_or(pm.get_id()),
                    )
                    .await?,
                )
            } else {
                None
            };

            Some(PaymentMethodListContext {
                card_details: None,
                #[cfg(feature = "payouts")]
                bank_transfer_details: None,
                #[cfg(feature = "payouts")]
                wallet_details,
                hyperswitch_token_data: is_payment_associated
                    .then_some(PaymentTokenData::wallet_token(pm.get_id().clone())),
            })
        }

        #[cfg(feature = "payouts")]
        enums::PaymentMethod::BankTransfer => Some(PaymentMethodListContext {
            card_details: None,
            bank_transfer_details: Some(
                get_bank_from_vault(
                    state,
                    key_store,
                    parent_payment_method_token.as_ref(),
                    &pm.customer_id.clone().get_required_value("customer_id")?,
                    &pm.merchant_id,
                    pm.locker_id.as_ref().unwrap_or(pm.get_id()),
                )
                .await?,
            ),
            #[cfg(feature = "payouts")]
            wallet_details: None,
            hyperswitch_token_data: parent_payment_method_token
                .map(|token| PaymentTokenData::temporary_generic(token.clone())),
        }),

        // No payment token can be resolved for any other saved payment method (pay later,
        // voucher, gift card, ...): a temporary token would point to nothing in the vault, so
        // confirming with it fails. Such payment methods are left out of the list instead.
        _ => None,
    };

    Ok(payment_method_retrieval_context)
}

#[cfg(feature = "v1")]
async fn perform_surcharge_ops(
    payment_intent: Option<&storage::PaymentIntent>,
    payment_attempt: Option<&storage::PaymentAttempt>,
    state: &routes::SessionState,
    platform: &domain::Platform,
    business_profile: Option<Profile>,
    response: &mut api::CustomerPaymentMethodsListResponse,
) -> Result<(), error_stack::Report<errors::ApiErrorResponse>> {
    if let Some((payment_attempt, payment_intent, business_profile)) = payment_attempt
        .zip(payment_intent)
        .zip(business_profile)
        .map(|((pa, pi), bp)| (pa, pi, bp))
    {
        Box::pin(call_surcharge_decision_management_for_saved_card(
            state,
            platform,
            &business_profile,
            payment_attempt,
            payment_intent.clone(),
            response,
        ))
        .await?;
    }

    Ok(())
}

#[cfg(feature = "v2")]
pub async fn perform_surcharge_ops(
    _payment_intent: Option<storage::PaymentIntent>,
    _state: &routes::SessionState,
    _platform: &domain::Platform,
    _business_profile: Option<Profile>,
    _response: &mut api_models::payment_methods::CustomerPaymentMethodsListResponse,
) -> Result<(), error_stack::Report<errors::ApiErrorResponse>> {
    todo!()
}

#[cfg(feature = "v1")]
pub async fn get_mca_status(
    is_connector_agnostic_mit_enabled: bool,
    connector_mandate_details: Option<CommonMandateReference>,
    network_transaction_id: Option<&String>,
    merchant_connector_accounts: Option<&domain::MerchantConnectorAccountsWithoutEncrypted>,
) -> errors::RouterResult<bool> {
    let agnostic_mit = is_connector_agnostic_mit_enabled && network_transaction_id.is_some();

    let mandate_match = connector_mandate_details.is_some_and(|details| {
        merchant_connector_accounts.is_some_and(|mcas| {
            mcas.is_merchant_connector_account_id_in_connector_mandate_details(&details)
        })
    });

    Ok(agnostic_mit || mandate_match)
}

#[cfg(feature = "v1")]
pub fn is_eligible_for_saved_flow(
    pm: &domain::PaymentMethod,
    profile_id: Option<&id_type::ProfileId>,
    merchant_connector_accounts: &domain::MerchantConnectorAccountsWithoutEncrypted,
    pre_routing_results: Option<
        &HashMap<api_enums::PaymentMethodType, storage::PreRoutingConnectorChoice>,
    >,
) -> bool {
    // extract the MCA ID stored as the key in connector_payment_method_details.
    // The field is serialised as `{ "<mca_id>": <connector-specific payment method details> }`.
    let mca_id_str = match pm
        .connector_payment_method_details
        .as_ref()
        .and_then(|v| v.peek().as_object())
        .and_then(|obj| obj.keys().next())
        .map(|k| k.to_owned())
    {
        Some(id) => id,
        None => {
            logger::debug!(
                payment_method_id = %pm.payment_method_id,
                "bank redirect PM has no connector_payment_method_details – skipping"
            );
            return false;
        }
    };

    // verify the MCA is active and belongs to the profile.
    let is_mca_active = merchant_connector_accounts.iter().any(|mca| {
        mca.get_id().get_string_repr() == mca_id_str.as_str()
            && mca.disabled.is_some_and(|disabled| !disabled)
            && profile_id.is_none_or(|pid| *pid == mca.profile_id)
    });

    if !is_mca_active {
        logger::debug!(
            payment_method_id = %pm.payment_method_id,
            mca_id = %mca_id_str,
            "bank redirect PM's MCA is disabled or not found – skipping"
        );
        return false;
    }

    // Step 3 – if pre_routing_results are available, the MCA must top the list for this PM subtype.
    if let Some(pre_routing) = pre_routing_results {
        if let Some(pm_subtype) = pm.get_payment_method_subtype() {
            if let Some(routing_choice) = pre_routing.get(&pm_subtype) {
                let top_mca_id_str = match routing_choice {
                    storage::PreRoutingConnectorChoice::Single(choice) => choice
                        .merchant_connector_id
                        .as_ref()
                        .map(|id| id.get_string_repr().to_owned()),
                    storage::PreRoutingConnectorChoice::Multiple(choices) => choices
                        .first()
                        .and_then(|c| c.merchant_connector_id.as_ref())
                        .map(|id| id.get_string_repr().to_owned()),
                };

                let is_first_in_list = top_mca_id_str.as_deref() == Some(mca_id_str.as_str());
                if !is_first_in_list {
                    logger::debug!(
                        payment_method_id = %pm.payment_method_id,
                        mca_id = %mca_id_str,
                        top_routed_mca = ?top_mca_id_str,
                        "bank redirect PM's MCA does not top pre_routing_results – skipping"
                    );
                }
                return is_first_in_list;
            }
        }
    }

    true
}

#[cfg(feature = "v2")]
#[allow(clippy::too_many_arguments)]
pub async fn get_mca_status(
    state: &routes::SessionState,
    key_store: &domain::MerchantKeyStore,
    merchant_id: &id_type::MerchantId,
    is_connector_agnostic_mit_enabled: bool,
    connector_mandate_details: Option<&CommonMandateReference>,
    network_transaction_id: Option<&String>,
    merchant_connector_accounts: Option<&domain::MerchantConnectorAccounts>,
) -> bool {
    if is_connector_agnostic_mit_enabled && network_transaction_id.is_some() {
        return true;
    }
    match (connector_mandate_details, merchant_connector_accounts) {
        (Some(details), Some(mcas)) => {
            mcas.is_merchant_connector_account_id_in_connector_mandate_details(details)
        }
        _ => false,
    }
}

pub async fn decrypt_generic_data<T>(
    state: &routes::SessionState,
    data: Option<Encryption>,
    key_store: &domain::MerchantKeyStore,
) -> errors::RouterResult<Option<T>>
where
    T: serde::de::DeserializeOwned,
{
    let key = key_store.key.get_inner().peek();
    let identifier = Identifier::Merchant(key_store.merchant_id.clone());
    let decrypted_data = common_utils::metrics::utils::record_operation_time(
        domain::types::crypto_operation::<serde_json::Value, hyperswitch_masking::WithType>(
            &state.into(),
            type_name!(T),
            domain::types::CryptoOperation::DecryptOptional(data),
            identifier,
            key,
        ),
        &metrics::PAYMENT_METHOD_CRYPTO_DURATION,
        router_env::metric_attributes!(("operation", "decrypt")),
    )
    .await
    .and_then(|val| val.try_into_optionaloperation())
    .change_context(errors::StorageError::DecryptionError)
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("unable to decrypt data")?;

    decrypted_data
        .map(|decrypted_data| decrypted_data.into_inner().expose())
        .map(|decrypted_value| decrypted_value.parse_value("generic_data"))
        .transpose()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("unable to parse generic data value")
}

#[cfg(feature = "v1")]
pub async fn get_card_details_from_locker(
    state: &routes::SessionState,
    pm: &domain::PaymentMethod,
) -> errors::RouterResult<api::CardDetailFromLocker> {
    let card = Box::pin(get_card_from_locker(
        state,
        &pm.customer_id.clone().get_required_value("customer_id")?,
        &pm.merchant_id,
        pm.locker_id.as_ref().unwrap_or(pm.get_id()),
    ))
    .await
    .attach_printable("Error getting card from card vault")?
    .get_card();

    payment_methods::get_card_detail(pm, card)
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Get Card Details Failed")
}

#[cfg(feature = "v1")]
pub async fn get_lookup_key_from_locker(
    state: &routes::SessionState,
    payment_token: &str,
    pm: &domain::PaymentMethod,
    merchant_key_store: &domain::MerchantKeyStore,
) -> errors::RouterResult<api::CardDetailFromLocker> {
    let card_detail = Box::pin(get_card_details_from_locker(state, pm)).await?;
    let card = card_detail.clone();

    let resp = TempLockerCardSupport::create_payment_method_data_in_temp_locker(
        state,
        payment_token,
        card,
        pm,
        merchant_key_store,
    )
    .await?;
    Ok(resp)
}

pub async fn get_masked_bank_details(
    pm: &domain::PaymentMethod,
) -> errors::RouterResult<Option<MaskedBankDetails>> {
    #[cfg(feature = "v1")]
    let payment_method_data = pm
        .payment_method_data
        .clone()
        .map(|x| x.into_inner().expose())
        .map(
            |v| -> Result<
                domain::PaymentMethodsData,
                error_stack::Report<errors::ApiErrorResponse>,
            > {
                v.parse_value::<domain::PaymentMethodsData>("PaymentMethodsData")
                    .change_context(errors::StorageError::DeserializationFailed)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to deserialize Payment Method Auth config")
            },
        )
        .transpose()?;

    #[cfg(feature = "v1")]
    match payment_method_data {
        Some(pmd) => match pmd {
            domain::PaymentMethodsData::Card(_) => Ok(None),
            domain::PaymentMethodsData::BankDetails(bank_details) => Ok(Some(MaskedBankDetails {
                mask: bank_details.mask,
                account_holder_name: None,
                bank_name: None,
            })),
            domain::PaymentMethodsData::BankRedirect(
                domain::BankRedirectDetailsPaymentMethod::OpenBanking {
                    masked_account_number,
                    masked_iban,
                    account_holder_name,
                    bank_name,
                    ..
                },
            ) => {
                let mask = masked_account_number
                    .map(|number| number.to_owned())
                    .or_else(|| masked_iban.map(|iban| iban.to_owned()));
                let account_holder_name = account_holder_name.map(|name| name.expose());
                let bank_name = bank_name.map(|name| name.to_display_name());

                Ok(mask.map(|mask| MaskedBankDetails {
                    mask,
                    account_holder_name,
                    bank_name,
                }))
            }
            domain::PaymentMethodsData::BankRedirect(
                domain::BankRedirectDetailsPaymentMethod::Trustly {
                    bank_last_digits,
                    account_holder_name,
                    bank_name,
                },
            ) => {
                let account_holder_name = account_holder_name.map(|name| name.expose());
                let bank_name = bank_name.map(|name| name.to_display_name());

                Ok(bank_last_digits.map(|mask| MaskedBankDetails {
                    mask,
                    account_holder_name,
                    bank_name,
                }))
            }
            domain::PaymentMethodsData::BankDebit(
                domain::BankDebitDetailsPaymentMethod::AchBankDebit {
                    masked_account_number,
                    ..
                },
            ) => Ok(Some(MaskedBankDetails {
                mask: masked_account_number,
                account_holder_name: None,
                bank_name: None,
            })),
            domain::PaymentMethodsData::WalletDetails(_) => Ok(None),
            _ => Ok(None),
        },
        None => Err(report!(errors::ApiErrorResponse::InternalServerError))
            .attach_printable("Unable to fetch payment method data"),
    }

    // TODO: Migrate PaymentMethodsData to domain model in v2 and remove this
    #[cfg(feature = "v2")]
    {
        let payment_method_data = pm.payment_method_data.clone().map(|x| x.into_inner());
        match payment_method_data {
            Some(pmd) => match pmd {
                domain::PaymentMethodsData::Card(_) => Ok(None),
                domain::PaymentMethodsData::BankDetails(bank_details) => {
                    Ok(Some(MaskedBankDetails {
                        mask: bank_details.mask,
                        account_holder_name: None,
                        bank_name: None,
                    }))
                }
                domain::PaymentMethodsData::WalletDetails(_) => Ok(None),
                _ => Ok(None),
            },
            None => Err(report!(errors::ApiErrorResponse::InternalServerError))
                .attach_printable("Unable to fetch payment method data"),
        }
    }
}

#[cfg(feature = "v1")]
pub async fn get_pm_list_context_for_bank_debit(
    pm: &domain::PaymentMethod,
    is_payment_associated: bool,
) -> errors::RouterResult<Option<PaymentMethodListContext>> {
    let payment_method_data = pm
        .payment_method_data
        .clone()
        .map(|x| x.into_inner().expose())
        .map(
            |v| -> Result<
                domain::PaymentMethodsData,
                error_stack::Report<errors::ApiErrorResponse>,
            > {
                v.parse_value::<domain::PaymentMethodsData>("PaymentMethodsData")
                    .change_context(errors::StorageError::DeserializationFailed)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to deserialize Payment Method Auth config")
            },
        )
        .transpose()?;

    match payment_method_data {
        Some(pmd) => match pmd {
            domain::PaymentMethodsData::Card(_) => {
                Err(errors::ApiErrorResponse::UnprocessableEntity {
                    message: "Card is not a valid entity".to_string(),
                }
                .into())
            }
            domain::PaymentMethodsData::WalletDetails(_) => {
                Err(errors::ApiErrorResponse::UnprocessableEntity {
                    message: "Wallet is not a valid entity".to_string(),
                }
                .into())
            }
            domain::PaymentMethodsData::BankDetails(bank_details) => {
                // Retrieve the pm_auth connector details so that it can be tokenized
                let connector_details = bank_details
                    .connector_details
                    .first()
                    .ok_or(errors::ApiErrorResponse::InternalServerError)?;

                let pm_type = pm
                    .get_payment_method_subtype()
                    .get_required_value("payment_method_type")
                    .attach_printable("PaymentMethodType not found")?;

                let pm = pm
                    .get_payment_method_type()
                    .get_required_value("payment_method")
                    .attach_printable("PaymentMethod not found")?;

                let token_data = BankAccountTokenData {
                    payment_method_type: pm_type,
                    payment_method: pm,
                    connector_details: connector_details.clone(),
                };

                let token_data = PaymentTokenData::AuthBankDebit(token_data);
                let payment_method_list_context = PaymentMethodListContext {
                    card_details: None,
                    #[cfg(feature = "payouts")]
                    bank_transfer_details: None,
                    #[cfg(feature = "payouts")]
                    wallet_details: None,
                    hyperswitch_token_data: is_payment_associated.then_some(token_data),
                };

                Ok(Some(payment_method_list_context))
            }
            domain::PaymentMethodsData::BankDebit(_) => {
                let token_data = PaymentTokenData::BankDebit(storage::BankDebitTokenData {
                    payment_method_id: pm.payment_method_id.clone(),
                    locker_id: pm.locker_id.clone(),
                });

                Ok(Some(PaymentMethodListContext {
                    card_details: None,
                    #[cfg(feature = "payouts")]
                    bank_transfer_details: None,
                    #[cfg(feature = "payouts")]
                    wallet_details: None,
                    hyperswitch_token_data: is_payment_associated.then_some(token_data),
                }))
            }
            domain::PaymentMethodsData::NetworkToken(_) => {
                Err(errors::ApiErrorResponse::UnprocessableEntity {
                    message: "Network Token is not a valid entity".to_string(),
                }
                .into())
            }
            domain::PaymentMethodsData::BankRedirect(_) => {
                Err(errors::ApiErrorResponse::UnprocessableEntity {
                    message: "Bank Redirect is not a valid entity".to_string(),
                }
                .into())
            }
        },
        None => Ok(None),
    }
}

#[cfg(feature = "v1")]
pub async fn get_pm_list_context_for_bank_redirect(
    pm: &domain::PaymentMethod,
    is_payment_associated: bool,
    profile_id: Option<&id_type::ProfileId>,
    merchant_connector_accounts: Option<&domain::MerchantConnectorAccountsWithoutEncrypted>,
    pre_routing_results: Option<
        &HashMap<api_enums::PaymentMethodType, storage::PreRoutingConnectorChoice>,
    >,
) -> errors::RouterResult<Option<PaymentMethodListContext>> {
    let payment_method_data = pm
        .payment_method_data
        .clone()
        .map(|x| x.into_inner().expose())
        .map(
            |v| -> Result<
                domain::PaymentMethodsData,
                error_stack::Report<errors::ApiErrorResponse>,
            > {
                v.parse_value::<domain::PaymentMethodsData>("PaymentMethodsData")
                    .change_context(errors::StorageError::DeserializationFailed)
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to deserialize Payment Method Auth config")
            },
        )
        .transpose()?;

    match payment_method_data {
        Some(domain::PaymentMethodsData::BankRedirect(_)) => {
            let is_eligible = merchant_connector_accounts.is_some_and(|mcas| {
                is_eligible_for_saved_flow(pm, profile_id, mcas, pre_routing_results)
            });

            if is_eligible {
                let token_data = PaymentTokenData::BankRedirect(storage::BankRedirectTokenData {
                    payment_method_id: pm.payment_method_id.clone(),
                    locker_id: pm.locker_id.clone(),
                });

                Ok(Some(PaymentMethodListContext {
                    card_details: None,
                    #[cfg(feature = "payouts")]
                    bank_transfer_details: None,
                    #[cfg(feature = "payouts")]
                    wallet_details: None,
                    hyperswitch_token_data: is_payment_associated.then_some(token_data),
                }))
            } else {
                Ok(None)
            }
        }
        Some(_) => Err(errors::ApiErrorResponse::UnprocessableEntity {
            message: "Payment method data is not bank redirect".to_string(),
        }
        .into()),
        None => Ok(None),
    }
}

pub async fn update_last_used_at(
    payment_method: &domain::PaymentMethod,
    state: &routes::SessionState,
    storage_scheme: MerchantStorageScheme,
    key_store: &domain::MerchantKeyStore,
) -> errors::RouterResult<domain::PaymentMethod> {
    let update_last_used = storage::PaymentMethodUpdate::LastUsedUpdate {
        last_used_at: common_utils::date_time::now(),
    };

    state
        .store
        .update_payment_method(
            key_store,
            payment_method.clone(),
            update_last_used,
            storage_scheme,
            // Last-used-only updates do not change PM modular compatibility data.
            None,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to update the last_used_at in db")
}
#[cfg(feature = "payouts")]
pub async fn get_bank_from_vault(
    state: &routes::SessionState,
    key_store: &domain::MerchantKeyStore,
    temp_token: Option<&String>,
    customer_id: &id_type::CustomerId,
    merchant_id: &id_type::MerchantId,
    token_ref: &str,
) -> errors::RouterResult<api::BankTransferPayout> {
    let payment_method =
        get_encrypted_data_from_vault(state, key_store, customer_id, merchant_id, token_ref)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Error getting payment method from locker")?;
    let pm_parsed: api::PayoutMethodData = payment_method
        .peek()
        .to_string()
        .parse_struct("PayoutMethodData")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;
    match &pm_parsed {
        api::PayoutMethodData::Bank(bank) => {
            if let Some(token) = temp_token {
                vault::Vault::store_payout_method_data_in_locker(
                    state,
                    Some(token.clone()),
                    &pm_parsed,
                    Some(customer_id.to_owned()),
                    key_store,
                    None,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error storing payout method data in temporary locker")?;
            }
            let bank_data = api::BankTransferPayout::try_from(bank.to_owned())
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error converting bank transfer data")?;
            Ok(bank_data)
        }
        api::PayoutMethodData::BankTransfer(bank) => {
            if let Some(token) = temp_token {
                vault::Vault::store_payout_method_data_in_locker(
                    state,
                    Some(token.clone()),
                    &pm_parsed,
                    Some(customer_id.to_owned()),
                    key_store,
                    None,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error storing payout method data in temporary locker")?;
            }
            Ok(bank.to_owned())
        }
        api::PayoutMethodData::Card(_) => Err(errors::ApiErrorResponse::InvalidRequestData {
            message: "Expected bank details, found card details instead".to_string(),
        }
        .into()),
        api::PayoutMethodData::Wallet(_) => Err(errors::ApiErrorResponse::InvalidRequestData {
            message: "Expected bank details, found wallet details instead".to_string(),
        }
        .into()),
        api::PayoutMethodData::BankRedirect(_) => {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Expected bank details, found bank redirect details instead".to_string(),
            }
            .into())
        }
        api::PayoutMethodData::Passthrough(_) => {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Expected bank details, found passthrough details instead".to_string(),
            }
            .into())
        }
        api::PayoutMethodData::GiftCard(_) => Err(errors::ApiErrorResponse::InvalidRequestData {
            message: "Expected bank details, found gift card details instead".to_string(),
        }
        .into()),
    }
}

#[cfg(feature = "v1")]
pub async fn get_bank_debit_from_hs_locker(
    state: &routes::SessionState,
    provider: &domain::Provider,
    customer_id: &id_type::CustomerId,
    token_ref: &str,
) -> errors::RouterResult<hyperswitch_domain_models::payment_method_data::BankDebitDetail> {
    let should_trigger_fingerprint_migration =
        payment_method_utils::get_should_trigger_fingerprint_migration(
            state,
            Some(customer_id),
            provider.get_provider_merchant_id(),
        )
        .await;

    let payload = encode_vault_retrieve_request(
        should_trigger_fingerprint_migration,
        provider.get_account().get_id().clone(),
        customer_id,
        token_ref,
    )?;

    let resp = vault::call_to_vault::<pm_types::VaultRetrieve>(state, payload, None, None)
        .await
        .change_context(errors::VaultError::VaultAPIError)
        .attach_printable("Call to vault failed")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    let stored_pm_resp: pm_types::VaultRetrieveResponse = resp
        .parse_struct("VaultRetrieveResponse")
        .change_context(errors::VaultError::ResponseDeserializationFailed)
        .attach_printable("Failed to parse data into VaultRetrieveResponse")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    match stored_pm_resp.data {
        hyperswitch_domain_models::vault::PaymentMethodVaultingData::BankDebit(
            bank_debit_detail,
        ) => Ok(bank_debit_detail),
        _ => Err(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid payment method data found")?,
    }
}

#[cfg(feature = "v1")]
pub async fn get_bank_redirect_from_hs_locker(
    state: &routes::SessionState,
    provider: &domain::Provider,
    customer_id: &id_type::CustomerId,
    token_ref: &str,
) -> errors::RouterResult<hyperswitch_domain_models::payment_method_data::BankRedirectDetail> {
    let vault_request = pm_types::VaultRetrieveRequest {
        entity_id: hyperswitch_domain_models::vault::V1VaultEntityId::new(
            provider.get_account().get_id().clone(),
            customer_id.to_owned(),
        ),
        vault_id: hyperswitch_domain_models::payment_methods::VaultId::generate(
            token_ref.to_owned(),
        ),
    };
    let payload = vault_request
        .encode_to_vec()
        .change_context(errors::VaultError::RequestEncodingFailed)
        .attach_printable("Failed to encode VaultRetrieveRequest")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    let resp = vault::call_to_vault::<pm_types::VaultRetrieve>(state, payload, None, None)
        .await
        .change_context(errors::VaultError::VaultAPIError)
        .attach_printable("Call to vault failed")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    let stored_pm_resp: pm_types::VaultRetrieveResponse = resp
        .parse_struct("VaultRetrieveResponse")
        .change_context(errors::VaultError::ResponseDeserializationFailed)
        .attach_printable("Failed to parse data into VaultRetrieveResponse")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    match stored_pm_resp.data {
        hyperswitch_domain_models::vault::PaymentMethodVaultingData::BankRedirect(
            bank_redirect_detail,
        ) => Ok(bank_redirect_detail),
        _ => Err(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid payment method data found")?,
    }
}

#[cfg(feature = "v1")]
pub async fn get_wallet_from_hs_locker(
    state: &routes::SessionState,
    provider: &domain::Provider,
    customer_id: &id_type::CustomerId,
    token_ref: &str,
) -> errors::RouterResult<hyperswitch_domain_models::payment_method_data::WalletDetail> {
    let should_trigger_fingerprint_migration =
        payment_method_utils::get_should_trigger_fingerprint_migration(
            state,
            Some(customer_id),
            provider.get_provider_merchant_id(),
        )
        .await;

    let payload = encode_vault_retrieve_request(
        should_trigger_fingerprint_migration,
        provider.get_account().get_id().clone(),
        customer_id,
        token_ref,
    )?;

    let resp = vault::call_to_vault::<pm_types::VaultRetrieve>(state, payload, None, None)
        .await
        .change_context(errors::VaultError::VaultAPIError)
        .attach_printable("Call to vault failed")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    let stored_pm_resp: pm_types::VaultRetrieveResponse = resp
        .parse_struct("VaultRetrieveResponse")
        .change_context(errors::VaultError::ResponseDeserializationFailed)
        .attach_printable("Failed to parse data into VaultRetrieveResponse")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;

    match stored_pm_resp.data {
        hyperswitch_domain_models::vault::PaymentMethodVaultingData::Wallet(wallet_detail) => {
            Ok(wallet_detail)
        }
        _ => Err(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Invalid payment method data found")?,
    }
}

#[cfg(feature = "v1")]
pub struct TempLockerCardSupport;

#[cfg(feature = "v1")]
impl TempLockerCardSupport {
    #[instrument(skip_all)]
    async fn create_payment_method_data_in_temp_locker(
        state: &routes::SessionState,
        payment_token: &str,
        card: api::CardDetailFromLocker,
        pm: &domain::PaymentMethod,
        merchant_key_store: &domain::MerchantKeyStore,
    ) -> errors::RouterResult<api::CardDetailFromLocker> {
        let card_number = card.card_number.clone().get_required_value("card_number")?;
        let card_exp_month = card
            .expiry_month
            .clone()
            .expose_option()
            .get_required_value("expiry_month")?;
        let card_exp_year = card
            .expiry_year
            .clone()
            .expose_option()
            .get_required_value("expiry_year")?;
        let card_holder_name = card
            .card_holder_name
            .clone()
            .expose_option()
            .unwrap_or_default();
        let card_network = card.card_network.clone();
        let value1 = payment_methods::mk_card_value1(
            card_number,
            card_exp_year,
            card_exp_month,
            Some(card_holder_name),
            None,
            None,
            None,
            card_network,
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error getting Value1 for locker")?;
        let value2 = payment_methods::mk_card_value2(
            None,
            None,
            None,
            pm.customer_id.clone(),
            Some(pm.get_id().to_string()),
        )
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Error getting Value2 for locker")?;

        let value1 = vault::VaultPaymentMethod::Card(value1);
        let value2 = vault::VaultPaymentMethod::Card(value2);

        let value1 = value1
            .encode_to_string_of_json()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Wrapped value1 construction failed when saving card to locker")?;

        let value2 = value2
            .encode_to_string_of_json()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Wrapped value2 construction failed when saving card to locker")?;

        let lookup_key = vault::create_tokenize_without_configurable_expiry(
            state,
            value1,
            Some(value2),
            payment_token.to_string(),
            merchant_key_store.key.get_inner(),
        )
        .await?;
        vault::add_delete_tokenized_data_task(
            &*state.store,
            &lookup_key,
            enums::PaymentMethod::Card,
            state.conf.application_source,
        )
        .await?;
        metrics::TOKENIZED_DATA_COUNT.add(1, &[]);
        metrics::TASKS_ADDED_COUNT.add(
            1,
            router_env::metric_attributes!(("flow", "DeleteTokenizeData")),
        );
        Ok(card)
    }
}

pub async fn create_encrypted_data<T>(
    key_manager_state: &KeyManagerState,
    key_store: &domain::MerchantKeyStore,
    data: T,
) -> Result<Encryptable<Secret<serde_json::Value>>, error_stack::Report<errors::StorageError>>
where
    T: std::fmt::Debug + serde::Serialize,
{
    let key = key_store.key.get_inner().peek();
    let identifier = Identifier::Merchant(key_store.merchant_id.clone());

    let encoded_data = Encode::encode_to_value(&data)
        .change_context(errors::StorageError::SerializationFailed)
        .attach_printable("Unable to encode data")?;

    let secret_data = Secret::<_, hyperswitch_masking::WithType>::new(encoded_data);

    let encrypted_data = domain::types::crypto_operation(
        key_manager_state,
        type_name!(payment_method::PaymentMethod),
        domain::types::CryptoOperation::Encrypt(secret_data),
        identifier.clone(),
        key,
    )
    .await
    .and_then(|val| val.try_into_operation())
    .change_context(errors::StorageError::EncryptionError)
    .attach_printable("Unable to encrypt data")?;

    Ok(encrypted_data)
}

pub async fn list_countries_currencies_for_connector_payment_method(
    state: routes::SessionState,
    req: ListCountriesCurrenciesRequest,
    _profile_id: Option<id_type::ProfileId>,
) -> errors::RouterResponse<ListCountriesCurrenciesResponse> {
    Ok(services::ApplicationResponse::Json(
        list_countries_currencies_for_connector_payment_method_util(
            state.conf.pm_filters.clone(),
            req.connector,
            req.payment_method_type,
        )
        .await,
    ))
}

// This feature will be more efficient as a WASM function rather than as an API.
// So extracting this logic to a separate function so that it can be used in WASM as well.
pub async fn list_countries_currencies_for_connector_payment_method_util(
    connector_filters: settings::ConnectorFilters,
    connector: api_enums::Connector,
    payment_method_type: api_enums::PaymentMethodType,
) -> ListCountriesCurrenciesResponse {
    let payment_method_type =
        settings::PaymentMethodFilterKey::PaymentMethodType(payment_method_type);

    let (currencies, country_codes) = connector_filters
        .0
        .get(&connector.to_string())
        .and_then(|filter| filter.0.get(&payment_method_type))
        .map(|filter| (filter.currency.clone(), filter.country.clone()))
        .unwrap_or_else(|| {
            connector_filters
                .0
                .get("default")
                .and_then(|filter| filter.0.get(&payment_method_type))
                .map_or((None, None), |filter| {
                    (filter.currency.clone(), filter.country.clone())
                })
        });

    let currencies =
        currencies.unwrap_or_else(|| api_enums::Currency::iter().collect::<HashSet<_>>());
    let country_codes =
        country_codes.unwrap_or_else(|| api_enums::CountryAlpha2::iter().collect::<HashSet<_>>());

    ListCountriesCurrenciesResponse {
        currencies,
        countries: country_codes
            .into_iter()
            .map(|country_code| CountryCodeWithName {
                code: country_code,
                name: common_enums::Country::from_alpha2(country_code),
            })
            .collect(),
    }
}

#[cfg(feature = "v1")]
pub async fn tokenize_card_flow(
    state: &routes::SessionState,
    req: domain::CardNetworkTokenizeRequest,
    provider: &domain::Provider,
    initiator: Option<&domain::Initiator>,
) -> errors::RouterResult<api::CardNetworkTokenizeResponse> {
    match req.data {
        domain::TokenizeDataRequest::Card(ref card_req) => {
            let executor = tokenize::CardNetworkTokenizeExecutor::new(
                state,
                provider,
                card_req,
                &req.customer,
            );
            let builder =
                tokenize::NetworkTokenizationBuilder::<tokenize::TokenizeWithCard>::default();
            execute_card_tokenization(executor, builder, card_req, initiator).await
        }
        domain::TokenizeDataRequest::ExistingPaymentMethod(ref payment_method) => {
            let executor = tokenize::CardNetworkTokenizeExecutor::new(
                state,
                provider,
                payment_method,
                &req.customer,
            );
            let builder =
                tokenize::NetworkTokenizationBuilder::<tokenize::TokenizeWithPmId>::default();
            Box::pin(execute_payment_method_tokenization(
                executor,
                builder,
                payment_method,
                initiator,
            ))
            .await
        }
    }
}

#[cfg(feature = "v1")]
pub async fn execute_card_tokenization(
    executor: tokenize::CardNetworkTokenizeExecutor<'_, domain::TokenizeCardRequest>,
    builder: tokenize::NetworkTokenizationBuilder<'_, tokenize::TokenizeWithCard>,
    req: &domain::TokenizeCardRequest,
    initiator: Option<&domain::Initiator>,
) -> errors::RouterResult<api::CardNetworkTokenizeResponse> {
    // Validate request and get optional customer
    let optional_customer = executor
        .validate_request_and_fetch_optional_customer()
        .await?;
    let builder = builder.set_validate_result();

    // Perform BIN lookup and validate card network
    let optional_card_info = executor
        .fetch_bin_details_and_validate_card_network(
            req.raw_card_number.clone(),
            req.card_issuer.as_ref(),
            req.card_network.as_ref(),
            req.card_type.as_ref(),
            req.card_issuing_country.as_ref(),
        )
        .await?;
    let builder = builder.set_card_details(req, optional_card_info);

    // Create customer if not present
    let customer = match optional_customer {
        Some(customer) => customer,
        None => executor.create_customer(initiator).await?,
    };
    let builder = builder.set_customer(&customer);

    // Tokenize card
    let (optional_card, optional_cvc) = builder.get_optional_card_and_cvc();
    let domain_card = optional_card
        .get_required_value("card")
        .change_context(errors::ApiErrorResponse::InternalServerError)?;
    let customer_id =
        customer
            .id
            .as_ref()
            .ok_or(errors::ApiErrorResponse::MissingRequiredField {
                field_name: "customer_id".into(),
            })?;
    let network_token_details = executor
        .tokenize_card(customer_id, &domain_card, optional_cvc)
        .await?;
    let builder = builder.set_token_details(&network_token_details);

    // Store card and token in locker
    let store_card_and_token_resp = executor
        .store_card_and_token_in_locker(&network_token_details, &domain_card, customer_id)
        .await?;
    let builder = builder.set_stored_card_response(&store_card_and_token_resp);
    let builder = builder.set_stored_token_response(&store_card_and_token_resp);

    // Create payment method
    let payment_method = executor
        .create_payment_method(
            &store_card_and_token_resp,
            &network_token_details,
            &domain_card,
            customer_id,
        )
        .await?;
    let builder = builder.set_payment_method_response(&payment_method);

    Ok(builder.build())
}

#[cfg(feature = "v1")]
pub async fn execute_payment_method_tokenization(
    executor: tokenize::CardNetworkTokenizeExecutor<'_, domain::TokenizePaymentMethodRequest>,
    builder: tokenize::NetworkTokenizationBuilder<'_, tokenize::TokenizeWithPmId>,
    req: &domain::TokenizePaymentMethodRequest,
    initiator: Option<&domain::Initiator>,
) -> errors::RouterResult<api::CardNetworkTokenizeResponse> {
    // Fetch payment method
    let payment_method = executor
        .fetch_payment_method(&req.payment_method_id)
        .await?;
    let builder = builder.set_payment_method(&payment_method);

    // Validate payment method and customer
    let (locker_id, customer) = executor
        .validate_request_and_locker_reference_and_customer(&payment_method)
        .await?;
    let builder = builder.set_validate_result(&customer);

    let customer_id =
        customer
            .id
            .as_ref()
            .ok_or(errors::ApiErrorResponse::MissingRequiredField {
                field_name: "customer_id".into(),
            })?;

    // Fetch card from locker
    let card_details = Box::pin(get_card_from_locker(
        executor.state,
        customer_id,
        executor.merchant_account.get_id(),
        &locker_id,
    ))
    .await?
    .get_card();

    // Perform BIN lookup and validate card network
    let optional_card_info = executor
        .fetch_bin_details_and_validate_card_network(
            card_details.card_number.clone(),
            None,
            None,
            None,
            None,
        )
        .await?;
    let builder = builder.set_card_details(&card_details, optional_card_info, req.card_cvc.clone());

    // Tokenize card
    let (optional_card, optional_cvc) = builder.get_optional_card_and_cvc();
    let domain_card = optional_card.get_required_value("card")?;
    let network_token_details = executor
        .tokenize_card(customer_id, &domain_card, optional_cvc)
        .await?;
    let builder = builder.set_token_details(&network_token_details);

    // Store token in locker
    let store_token_resp = executor
        .store_network_token_in_locker(
            &network_token_details,
            customer_id,
            card_details.name_on_card.clone(),
            card_details.nick_name.clone().map(Secret::new),
        )
        .await?;
    let builder = builder.set_stored_token_response(&store_token_resp);

    // Update payment method
    let updated_payment_method = executor
        .update_payment_method(
            &store_token_resp,
            payment_method,
            &network_token_details,
            &domain_card,
            initiator,
        )
        .await?;
    let builder = builder.set_payment_method(&updated_payment_method);

    Ok(builder.build())
}
